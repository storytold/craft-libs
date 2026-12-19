# Consumer compatibility verification

From the craft-libs checkout, name the consumer checkout and the package to test:

    cargo run --locked -p craft-xtask --features compat --bin craft-compat -- \
      --consumer ../vectorcraft --target-pkg vectorcraft-ui-egui

By default the candidate is the current craft-libs working tree. The report records its
commit and whether the tree is dirty. Pass a Git revision with --revision to use a detached
candidate checkout. Add --json for a single JSON document on stdout, or --output report.json
to save the same report atomically. Progress and diagnostics go to stderr.

The runner reads the committed consumer lockfile and tests a detached checkout with
cargo test --locked --no-fail-fast. It patches each craft-libs package named by the lockfile
to the candidate path, then uses cargo tree --offline to confirm those paths before testing
the candidate offline. An incomplete set of patches or an unavailable dependency fails the
comparison. Cargo configuration and build output for the comparison live in its temporary
run directory. The original consumer checkout, lockfile and build cache are left alone.

Both phases run the selected package's test executables and doctests. The comparison uses
test names and harness order to distinguish pre-existing failures from new ones. A partial
or empty run cannot verify compatibility. Use --skip-baseline for a candidate-only diagnostic
run, which cannot return a passing compatibility status.

A completed comparison reports COMPATIBLE, CANDIDATE_REGRESSION, BASELINE_FAILURE, or
FIXED_IN_CANDIDATE. Regressions, incomplete comparisons, and cleanup failures make the
command exit unsuccessfully. The report includes the selected revisions, test counts, and
any cleanup errors. The overall status is PASS when compatibility is verified, or
FAIL_REGRESSION when the comparison detects a regression. When verification is
incomplete, the report gives the reason, such as INCOMPLETE_PATCH_COVERAGE,
VACUOUS_EXECUTION_REJECTED, or INFRASTRUCTURE_FAILURE.

Compare trusted checkouts. Their tests run with your permissions. An interrupted process
can leave its temporary worktrees registered. After confirming it has stopped, use
git worktree list to find the run's checkouts and git worktree remove to remove them.
Review any changes left in a checkout before removing it.
