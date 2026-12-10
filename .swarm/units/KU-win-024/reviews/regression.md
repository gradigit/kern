# KU-win-024 regression review

- Unit: KU-win-024 (packaging basics: manifest, icon, version resource, portable zip, CI artifact)
- Reviewer: regression reviewer (independent re-run, not the builder)
- Date: 2026-12-10
- Baseline: `07c14d5` (KU-win-023 accepted)
- Logs: `.swarm/scratch/KU-win-024/reviewer-*.log` and `linux-build-copy-*.log`

## Verdict

**pass-with-findings** - no regression found. All five regression checks pass; the three findings are
advisory (one low, two info), none blocks acceptance and none is caused by this unit's behavior.

## Checks

| # | Check | Evidence | Result |
|---|---|---|---|
| 1 | No existing test weakened; all suites pass | `cargo test --workspace --no-fail-fast`: 53 suites, **712 passed, 0 failed, 0 ignored** (`reviewer-test.log`). `git diff` touches no test file; no `#[ignore]` added; the new `tests/packaging.rs` is additive (12 tests: 6 structural + 6 shared `resource::tests`). | pass |
| 2 | Linux build without resources succeeds; output unchanged | `cargo build --release` exit 0, no warnings (`reviewer-build.log`). The verbose rustc line for `kern_shell` carries no `-C link-arg` (`linux-build-copy-with-buildrs.log`). In an isolated copy, replacing `build.rs` with `fn main() {}` produced a **byte-identical** binary: `sha256 b2d4037e6b8beeecea2cb6a768b629404931a157c99809b1c57bd9d63f556326` both ways (`linux-build-copy-empty-buildrs.log`). | pass |
| 3 | No dependency churn | `git diff -- windows/Cargo.toml windows/Cargo.lock` is empty and `git status` lists neither. `build.rs` uses only `std` (`embed-resource` was not added, unlike the plan's initial idea). | pass |
| 4 | GNU-target check still passes | `cargo check --workspace --target x86_64-pc-windows-gnu` exit 0 with only the intended `windres` warning (`reviewer-check-gnu.log`); `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` exit 0 (`reviewer-clippy-gnu.log`). | pass |
| 5 | Scope: only OWN paths modified (+ orchestrator `program.md`) | Tracked: `.github/workflows/windows.yml` (OWN) and `.swarm/program.md` (orchestrator). Untracked new: `windows/AppManifest.xml`, `windows/kern.rc`, `windows/assets/`, `windows/scripts/{gen-icon.py,package-windows.ps1}`, `windows/crates/kern-shell/{build.rs,build_support/,tests/packaging.rs}`, `.swarm/units/KU-win-024/` - all OWN or unit artifacts. `windows/.swarm/` is pre-existing (see F-RR-003). | pass |

Supporting gates re-run by the reviewer, all exit 0: host clippy `-D warnings` (`reviewer-clippy-host.log`),
`cargo fmt --all -- --check`, `python3 windows/scripts/gen-icon.py --check` (ICO up to date, 83,244 bytes,
6 entries), and a YAML parse of `.github/workflows/windows.yml` (9 steps in the `windows` job).

## Comparison: KU-win-023 baseline vs KU-win-024

| Item | Baseline (07c14d5 / KU-win-023) | KU-win-024 | Delta |
|---|---|---|---|
| Workspace tests | 700 passed, 0 failed | 712 passed, 0 failed | **+12** (new packaging tests), 0 removed |
| Test sources | - | no tracked test file modified | additive only |
| `windows/Cargo.toml` / `Cargo.lock` | - | unchanged | none |
| Linux release build | succeeded | succeeded, no warnings | unchanged output (byte-identical with/without `build.rs`) |
| GNU `cargo check` | exit 0 | exit 0, same `windres` warning | unchanged |
| Host / GNU clippy `-D warnings`, fmt | clean | clean | unchanged |
| Tracked files modified | - | `windows.yml` (OWN) + `program.md` (orchestrator) | within scope |

## Findings

### F-RR-001 - ICO stores 16/32/48 px entries as PNG, not DIB (advisory)

- **Severity:** low (S4) - **Confidence:** medium
- **Evidence:** entry dump of `windows/assets/kern.ico` (PNG signature at every offset): 16x16 (716 B),
  32x32 (1,820 B), 48x48 (3,963 B), 64x64 (5,280 B), 128x128 (16,647 B), 256x256 (54,716 B).
- **Expected:** Windows shell icon extraction works with PNG entries on Vista+, but the classic GDI
  icon APIs (`LoadIcon`/`LoadImage`/`ExtractIconEx`) are documented to not decode PNG-compressed entries;
  the usual guidance is DIB for sizes <= 48 px and PNG only for 256 px.
- **Actual:** every size is PNG-compressed.
- **Impact:** no regression today - `WNDCLASSW.hIcon` is still null, so the app does not load the icon.
  The report's follow-up (load `IDI_KERN` for the window class) may fail to render the small sizes;
  either validate on Windows first or store 16/32/48 as DIB. The report already lists icon rendering
  as unvalidated on Windows.

### F-RR-002 - `find_msvc_rc` sorts SDK versions lexicographically (advisory)

- **Severity:** info - **Confidence:** high (mechanism), very low impact
- **Evidence:** `windows/crates/kern-shell/build.rs:141` `versions.sort()` over directory names such as
  `10.0.22621.0`.
- **Expected:** numeric version comparison when picking the "newest" SDK.
- **Actual:** lexicographic comparison - e.g. `10.0.9999.0` would sort after `10.0.22621.0` and win.
- **Impact:** none for real SDKs (all current build numbers are 5 digits), and CI falls back to the
  documented warning when nothing is found. Recording it only so the discovery code is honest.

### F-RR-003 - pre-existing `windows/.swarm/` untracked tree appears in `git status` (scope hygiene)

- **Severity:** info - **Confidence:** high
- **Evidence:** `windows/.swarm/` contains scratch logs from KU-win-011/021/023; the newest item is
  2026-12-10 08:23, while this unit's gate logs start 08:52 (`gate-build.log`) - so it predates the unit.
- **Expected:** the unit's change set contains only OWN paths.
- **Actual:** an extra untracked tree exists in `windows/` that is not attributable to KU-win-024.
- **Impact:** none for the unit, but staging must stay path-scoped (`git add windows/AppManifest.xml
  windows/kern.rc ...`), not `git add windows`, or stale scratch logs from earlier units would be
  committed.

## Notes (not findings)

- `actions/upload-artifact@v7` cannot be verified offline; it matches the repo's existing era of action
  versions (`actions/checkout@v7` in `ci.yml`).
- The known `kern-bench` timing flake did not trigger in this run (0 failed).
- `package-windows.ps1` was reviewed statically only (no PowerShell on this host); its execution and the
  `windows-latest` job remain Windows-only validation, as the build report already states.
