# KU-win-010 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | spec-conformance lane over all 1,322 examples + curated goldens | 1,322 examples, 2,032 blocks, 8,537 caret runs, all passing; inverse marker oracle + document coverage; 77 golden entries across every spec section | complete |
| AC-3 | mutation setup with documented bounded run | `windows/mutants.toml` (580 mutants: 18/344/218), `windows/scripts/mutants.sh` with signal trap; bounded `cache.rs` run: 16/16 viable caught; mixed run 18/18 | complete |
| AC-4 | clippy `-D warnings` and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-core, windows/scripts, mutants.toml, Cargo.lock, .swarm (program.md is orchestrator bookkeeping) | complete |

## Review disposition
- Adversarial: pass-with-findings (7 S3/S4). One-directional checks fixed with the inverse oracle; golden set-equality + explicit atomic regeneration; mutation reporting separated and the survivor killed; in-place termination trap added.
- Technical: PASS with 10 non-blocking findings. Document coverage and setext discrimination fixed; tab caveat documented; panic path hardened.
- Regression: pass-with-findings (3 S4). A/B over 1,380 documents: only the 9 expected spec shapes changed, all verified correct; no public API change.
- Brainstorm: next units viewport display map + UTF-16, storing `InlineParse` in the inline cache and wiring `decorate_block` to it, then decoration cache; Windows shell last (cannot be validated on this Linux host).

## Notes
- The full mutation scope (580 mutants) is deliberately sharded/on-demand; only `cache.rs` was run end-to-end.
- Deferred: per-file mutation test selection, worktree sharding, decoration cache.

Verdict: ACCEPTED.
