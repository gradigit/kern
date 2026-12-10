# KU-win-027 regression review

| | |
|---|---|
| Unit | KU-win-027 - settings + theme model |
| Reviewer | regression |
| Baseline | commit `35d52d9` (KU-win-026 accepted) + the uncommitted KU-win-027 tree |
| Diff reviewed | 13 tracked files (`windows/crates/kern-shell/**`, `windows/Cargo.lock`, `.swarm/program.md`), 4 new source/test files |
| Host | Linux, rustc 1.94.0, target `x86_64-pc-windows-gnu` installed |
| Verdict | **pass-with-findings** |

Severity: S1 blocks the unit, S2 major, S3 minor, S4 note/cosmetic.
Confidence: high / medium / low for the finding as stated.

## Gates re-run

All commands in `windows/`; full test log at `.swarm/scratch/KU-win-027/regression/workspace-test.log`.

| Command | Result |
|---|---|
| `cargo test --workspace --no-fail-fast` | exit 0 - 58 suites, **823 passed, 0 failed** (2 golden-regeneration and 1 wrap-regeneration tests ignored by design) |
| `cargo check --workspace --target x86_64-pc-windows-gnu` | exit 0 (only the pre-existing "no `windres`" resource warning) |
| `cargo clippy --workspace --all-targets -- -D warnings` | exit 0 |
| `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` | exit 0 |
| `cargo build --release` | exit 0 |
| `cargo fmt --all -- --check` / `git diff --check` | exit 0 / no whitespace errors |

## Comparison

| # | Check | Expected | Observed | Result |
|---|---|---|---|---|
| 1 | Previous tests pass, assertions intact, none weakened | every prior test still present and green | The diff removes **zero** `assert`/`#[test]` lines. The only edits to existing tests are additive: a `Effect::SaveConfig` arm in `tests/repro.rs` (exhaustive match) and a `ConfigMetrics` impl in `tests/shaped.rs`. Full run: 823 passed / 0 failed. Arithmetic is exact: KU-win-026 acceptance recorded 788 (`.swarm/units/KU-win-026/reconciliation.md`) + 15 (`tests/settings.rs`) + 20 new unit tests (config 9, theme 4, metrics 5, paint 2) = 823. Suite-by-suite diff against the last recorded full log shows only increases (no suite shrank). | PASS |
| 2 | Goldens updated deliberately, additive palette line, no prior assertion dropped | additions only | `paint_plan.golden` +2/-0 and `paint_plan_shaped.golden` +1/-0 (`git diff --numstat`); every hunk is one added `palette ...` line. Both golden comparison tests pass, i.e. the checked-in goldens equal the current render exactly. The light-palette hex line matches the removed `Theme::default()` value for all eleven old roles, and the 12th (`composition`) equals text, which is what the old painter used for the composition underline - the default appearance is unchanged. | PASS |
| 3 | All previous suites pass (`--no-fail-fast`), known flakes noted | no failures | exit 0, no failing suite. The known `kern-bench cli_contract::json_combines_with_save_and_compare_baseline` timing flake (`.swarm/program.md` backlog) did not reproduce. `wrap_equivalence::default_hooks_reproduce_the_pre_change_layout` takes 95 s, but it is the pre-existing slow suite (already >60 s in the KU-win-026 log), not a new slowdown. | PASS |
| 4 | `Cargo.lock` additive; `Cargo.toml` only the intended changes | no version/package churn | `windows/Cargo.lock` +2/-0: only `serde` and `serde_json` added to kern-shell's dependency list, no package or version changes. `windows/crates/kern-shell/Cargo.toml` +5/-0: `kern-layout` as a regular dependency (needed to delegate `TextMetrics::shape`), `serde` with `derive`, `serde_json`. Workspace `windows/Cargo.toml` untouched. | PASS |
| 5 | GNU-target check still passes | exit 0 | exit 0 with the pre-existing `windres` resource warning (also present in the KU-win-026 baseline). `clippy --all-targets` on the GNU target additionally compiles the test targets. | PASS |
| 6 | Scope: only OWN paths modified | kern-shell tree (+ Cargo.toml/lock), `kern-layout` only if needed, orchestrator files | Every modified path is under `windows/crates/kern-shell/**` or `windows/Cargo.lock`, plus `.swarm/program.md` (orchestrator). No `kern-layout` change was needed. Untracked: `.swarm/units/KU-win-027/` (the unit) and `windows/.swarm/` (pre-existing scratch from earlier units, latest entry Dec 10, i.e. before this unit). | PASS |

## Findings

### F-RR-001 - S3 - high - the `SaveConfig` host path can desync the painter font from the app metrics

- Evidence: `windows/crates/kern-shell/src/win32.rs`, `Effect::SaveConfig`. `App::handle(Event::SettingsChanged)` already rebuilds the metrics (`GdiMetrics::with_font_size` creates a new `FontInner`, i.e. a new memory DC and four `HFONT`s) and calls `set_metrics`. When the host then handles `SaveConfig`, it creates a **second** `GdiFont` at the same size and stores it in `host.font`; `GdiPainter` draws with `host.font` while layout measures with the app's metrics font.
- Expected: one font family per size (or the app's metrics sharing the host font), and, on failure, the DPI path's guarantee - old font *and* old metrics kept together, with the failure reported.
- Actual: two font families stay alive after every settings change (merged again only at the next DPI change), and if `GdiFont::new_at` fails the host silently keeps the old font while the app lays out for the new size: text would be positioned for one size and drawn at another, with no warning. The DPI handler explicitly reasons about this class of bug; the new `SaveConfig` path does not. Windows-only, so type-checked only.

### F-RR-002 - S4 - high - `App::handle` gained an `M: ConfigMetrics` bound

- Evidence: `windows/crates/kern-shell/src/app.rs`, `pub fn handle(...) -> Vec<Effect> where M: ConfigMetrics`; documented as only needed for `Event::SettingsChanged`.
- Expected: existing callers keep compiling unchanged.
- Actual: any out-of-tree metrics double that calls `handle` must now implement `ConfigMetrics`. All in-repo callers were updated (`tests/shaped.rs` added the impl; `MockMetrics` gets one in `metrics.rs`) and the whole workspace compiles and passes, so this is a source-compatibility note, not a runtime regression.

### F-RR-003 - S4 - high - code+link style color priority changed

- Evidence: the removed `gdi::Theme::style_color` matched `link` before `code`; the new `Style::role` resolves `code` before `link` (`windows/crates/kern-shell/src/paint.rs`), stated in the build report ("code wins over link") and locked by the new `style_colors_follow_the_marker_link_code_priority` test.
- Expected: for the default light theme, every previously painted color is unchanged.
- Actual: a run that is both a code span and a link (e.g. code inside a link label) changes from link blue to code teal. No prior test covered it (the old code was Windows-only), and the change is deliberate and documented - but it is a visible behavior change, not just a refactor.

### F-RR-004 - S4 - high - normalization warnings are dropped when settings are applied

- Evidence: `App::with_config` and the `Event::SettingsChanged` arm both do `let (config, _warnings) = config.normalized();` (`windows/crates/kern-shell/src/app.rs`).
- Expected: the warning policy that the load path implements (`ConfigWarning` for clamped/dropped values) also reaches the user when a settings change carries an out-of-range value.
- Actual: values from a settings UI are silently clamped, and the clamped value is what gets persisted through `Effect::SaveConfig`. Low impact today (no settings UI yet), but the asymmetry with `Config::load` is worth closing before the UI unit.

### F-RR-005 - S4 - high - `readable_width` is persisted but has no layout effect; no line-ending display policy

- Evidence: `Config.readable_width` is validated and saved but never read by layout; `Config` has no line-ending policy field.
- Expected: the brief's objective lists "readable width" and "line-ending display policy" as part of the settings model.
- Actual: both are documented as limitations in `.swarm/units/KU-win-027/build/report.md` (the plan's schema omitted the line-ending policy, and applying a readable column needs a layout margin concept outside this unit's boundary). Not a regression - flagged for the acceptance decision, not a defect in existing behavior.

### F-RR-006 - S3 - high - an unknown `theme` value discards the whole config file

- Evidence: `ThemeChoice` is a plain serde enum; `Config::load` maps any deserialization error to defaults + `ConfigWarning::Parse` (`windows/crates/kern-shell/src/config.rs`). The report's "Forward compatible" rule only covers unknown *fields*.
- Expected: a config written by a newer Kern with an extra theme variant should degrade like a newer `version` does - keep the known settings, warn, and ignore the unknown value.
- Actual: `{"theme":"solarized","font_size":20}` fails to parse as a whole, so font size, tab width and readable width fall back to defaults too; the next settings save then overwrites the file. Mitigated by the atomic save (the file is intact until a save happens) and by the warning box at startup, but the data is effectively lost on the next save. `#[serde(other)]`-style handling (or a string-typed field normalized later) would match the documented forward-compatibility intent.

## Notes

- The default light theme is provably unchanged: `Palette::LIGHT` equals the removed `Theme::default()` for every one of its fields, and `composition` equals `text` in all built-in palettes (what the old painter used for the composition underline and brush). The two goldens only gained their palette line.
- No test was weakened. The goldens were verified by re-running the comparing tests (they pass), not by trusting the checked-in diff.
- Windows-only host changes (`GdiMetrics::with_font_size`, `GdiBrushes::new`, startup load, `SaveConfig` handling) remain type-checked only, as the build report states; this review adds nothing to that gap and F-RR-001 lives exactly there.
- `windows/.swarm/` is pre-existing untracked scratch (nothing from this unit's build); an empty `windows/.swarm/scratch/KU-win-027/review/` directory appeared during the review window, presumably from a sibling reviewer, and contains nothing.
