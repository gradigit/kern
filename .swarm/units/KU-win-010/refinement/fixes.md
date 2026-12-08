# KU-win-010 finding triage (2026-12-07)

## Accepted (fix now)
- **Per-example checks are one-directional (F-AR-006, F-TR medium)** A no-op decoration passes 88% of examples. Add the inverse property: with the caret outside, every byte the block scanner classifies as a marker must be covered by a Hidden/HiddenBlock piece (and visible Text pieces must not contain marker bytes). Add caret sampling that guarantees at least one caret inside each construct (node-boundary carets).
- **Golden hygiene (F-AR-001/002, F-TR low)** Enforce `GOLDEN_SELECTION` as a set equality against the golden file. Regeneration must require an explicit env var (e.g. `KERN_REGENERATE_GOLDEN=1`) in addition to `--ignored`, and write atomically (temp file + rename). Expand the golden subset to include the just-fixed shapes and task lists (all 56 sections if cheap; the corpus is 30.8 KB).
- **Mutation reporting (F-AR-003/004, F-TR low)** Report the `cache.rs` score separately (16/16 viable caught) and label the 94.4% as a mixed run. Add a direct unit test for the `subtract_widgets` helper, or explicitly mark the survivor as possibly equivalent and unproven. Document the cargo-mutants v27 `--re` quirk that leaks `Claim` field mutants into every shard. Harden `mutants.sh` against ungraceful termination (trap SIGTERM/SIGHUP and restore).
- **Setext differential case (F-TR low)** The new case does not discriminate the bug it claims to pin. Make it discriminate or correct the report claim.
- **Document-level completeness (F-TR medium)** Add an assertion that block ranges cover the document exactly (no gaps) in the conformance lane.
- **`reveal_error` panic path (F-TR low)** Replace the panic with an error return or document why it is unreachable and assert it.
- **Tab/column caveat (F-TR low)** Document the tab-as-one-column caveat on the 3-column list guard.
- **Report wording** Correct the mutation-score description, the differential-corpus claim, and any overstated coverage.

## Deferred
- Per-file mutation test selection and worktree sharding (a mutation-throughput unit).
- Decoration cache / storing `InlineParse` in the inline cache / display map - next units.

## Rejected
- None.
