# Adversarial review - KU-win-027: settings + theme model

| | |
|---|---|
| Unit | KU-win-027 |
| Reviewer | adversarial subagent |
| Date | 2026-12-11 |
| Host | Linux (WSL2), rustc 1.94.0 |
| Verdict | **pass-with-findings** |
| Findings | 10: 0 S1, 0 S2, 4 S3, 6 S4 |

Inputs read: `windows/crates/kern-shell/src/{config,theme,metrics,app,paint,gdi,win32,file,lib}.rs`,
`windows/crates/kern-shell/tests/{settings,paint_plan_golden}.rs`, the shared test helpers and goldens,
`Cargo.toml`, and `.swarm/units/KU-win-027/{brief,plan}.md` + `build/report.md`.

Method: full read of the unit's code and tests, targeted probes compiled against the built
`kern-shell` rlib from `.swarm/scratch/KU-win-027/probe2.rs` (scratch only, no repo source touched),
and an independent re-run of the gates on this host:
`cargo test -p kern-shell` (all suites green), `cargo clippy -p kern-shell --all-targets -- -D warnings`,
`cargo fmt -p kern-shell -- --check`, and `cargo check -p kern-shell --target x86_64-pc-windows-gnu`
(only the known `windres` packaging warning).

## Findings

### F-AR-001 - Host and app can disagree on the palette/font after a failed settings apply (S3, confidence: high)

- **Evidence:** `win32.rs:847-887` (`Effect::SaveConfig`). The app has already switched `app.palette`
  and metrics inside `App::handle` (`app.rs:940-956`) before the host runs. The host then saves the
  config, shows a modal `warning_box` on a save error *before* rebuilding font/brushes
  (`win32.rs:849-854`), rebuilds the font best-effort (`860-862`), and rebuilds brushes only if
  `GdiBrushes::new` succeeds (`863-885`). On brush failure `host.palette`/`host.brushes` stay old while
  `app.palette` and every `PaintPlan.palette` are new. `GdiPainter` mixes the two sources: fills come
  from `host.brushes`, text from `plan.palette` (`gdi.rs:539-640`).
- **Repro:** force `GdiBrushes::new` to fail (GDI handle exhaustion / allocation failure) and inject
  `Event::SettingsChanged` switching Light -> Dark. Or make the config directory unwritable so
  `config.save` fails: the warning box pumps messages, so the window can paint during the box with
  old brushes and the new plan palette. Then observe a frame with dark-theme text `#d4d4d4` on the
  retained white background (~1.48:1) and dark selection/find fills that no longer match.
- **Expected:** a failed apply leaves app, plan and host on one consistent palette (and the warning is
  shown only once the state is consistent); a config that claims a theme is not persisted while the
  window still shows another.
- **Actual:** config is saved with the new theme, `app.palette` is new, host brushes/font are old, and
  the warning "the previous theme stays" is only true for the brushes, not for the plan text colors.
- **Fix:** make the host update transactional: create the font and brushes first, commit host fields
  only on success, and on failure revert `host.app.set_palette(host.palette)` (or paint from the host
  palette) before showing the box. Also consider not committing/saving in `App::handle` when
  `ConfigMetrics::with_config` returns `None` (`app.rs:944-955`), or surfacing that failure instead of
  silently saving a config the running metrics do not match.

### F-AR-002 - Relative `XDG_CONFIG_HOME`/`HOME` is accepted, so settings can follow the CWD (S3, confidence: high)

- **Evidence:** `config.rs:322-346`; the `set` helper only filters empty `OsStr`s (`328-330`). The
  module doc even states the intent ("an empty `XDG_CONFIG_HOME` must not resolve to a relative path",
  `config.rs:317-318`), but a non-empty relative value still does. The XDG Base Directory spec says
  relative values must be considered invalid and ignored.
- **Repro:** `config_path_for(Platform::Unix, None, Some(OsStr::new("relative/config")), Some(OsStr::new("/home/me")))`
  returns `Some("relative/config/kern/config.json")`; with `HOME="home"` and no XDG it returns
  `Some("home/.config/kern/config.json")`.
- **Expected:** relative base directories are ignored (XDG falls back to `$HOME/.config`, or the whole
  path is `None`), so settings live in one stable place.
- **Actual:** the config is read/written relative to the current working directory; launching from a
  different directory silently loses or relocates the settings.
- **Fix:** in `set`, require `Path::new(value).is_absolute()` (keep the empty check). Add cases for
  relative XDG and relative HOME to `platform_paths_follow_the_environment`.

### F-AR-003 - Overlay colors fail contrast, and the contrast test only covers text/caret on background (S3, confidence: high)

- **Evidence:** `theme.rs:279-298` asserts only `text/background >= 4.5` and `caret/background >= 3`.
  The painter draws text *over* selection and find fills (`gdi.rs:546-620`), but no test checks those
  pairs. Measured with the shipped `Color::contrast_ratio` (probe):
  - high-contrast active find: white text on `#ffff00` = **1.07:1** (effectively invisible);
  - dark active find: `#d4d4d4` on `#b8860b` = **2.20:1**;
  - high-contrast inactive find: white on `#808000` = **4.20:1** (below AA 4.5);
  - marker text: light `#8c8c8c` on white = **3.36:1**, dark `#808080` on `#1e1e1e` = **4.22:1**;
  - selection fill vs background: light 2.94, dark **1.96**, high-contrast **2.44** (below 3:1 non-text).
- **Repro:** `Palette::HIGH_CONTRAST.text.contrast_ratio(Palette::HIGH_CONTRAST.find_active)` etc.
- **Expected:** an accessibility theme keeps text readable over every highlight it paints (`>= 4.5`,
  or `>= 3` for large text), and a marker is still readable as text.
- **Actual:** the active find match in the high-contrast theme is the worst possible case (white on
  yellow) and fails even the 3:1 large-text floor; dark find_active and the light/dark markers also fail.
- **Fix:** retune `find_active`/`find_hit`/`marker` (or choose the run foreground from the fill's
  luminance), and extend the theme test to assert contrast for text over `selection`, `find_hit`,
  `find_active`, `find_bar`, plus each text-like role against `background`.

### F-AR-004 - A newer-version config is re-saved with its version but its unknown fields dropped (S3, confidence: high)

- **Evidence:** `config.rs:250-255` warns and loads known fields; `Config::save` (`config.rs:266-276`)
  serializes only this build's struct, keeping the loaded `version` value. The build report itself
  lists this as an open policy question (`build/report.md:248-249`).
- **Repro (probe):** write `{"version":99,"theme":"dark","future_setting":true}`, `Config::load`
  (theme Dark, `NewerVersion` warning), then `loaded.config.save(&path)`. The file now contains
  `"version": 99` but `future_setting` is gone.
- **Expected:** either the file stays untouched (no save when `version > CONFIG_VERSION`), or it is
  written honestly as version 1 (the subset actually understood) so a newer Kern migrates from known
  data, or unknown fields are preserved.
- **Actual:** the file claims schema 99 while missing schema-99 fields; a newer Kern will trust the
  version and silently lose the user's future settings.
- **Fix:** pick one of the policies above and test it. Refusing to overwrite a newer config (with a
  warning) is the safest for a settings file.

### F-AR-005 - A UTF-8 BOM makes the whole config fall back to defaults (S4, confidence: high)

- **Evidence:** `config.rs:237-247` parses the raw bytes with `serde_json::from_slice`, which does not
  skip a BOM (verified against the vendored serde_json parser).
- **Repro (probe):** `EF BB BF` + `{"theme":"dark","font_size":20.0}` -> `Config::load` returns
  defaults with `Parse { error: "expected value at line 1 column 1" }`.
- **Expected:** a BOM is tolerated (common from older Notepad / PowerShell 5.1 UTF-8 writers).
- **Actual:** every setting is lost until the user re-saves; the warning box is the only clue.
- **Fix:** strip a leading `EF BB BF` before parsing (and give a clear warning for UTF-16 input).
  Add a BOM case to the malformed/valid load tests.

### F-AR-006 - One bad field discards every good field (S4, confidence: high)

- **Evidence:** all-or-nothing `serde_json::from_slice::<Config>` (`config.rs:237`). Confirmed
  (probe) for a single wrong-typed field among valid ones
  (`{"theme":"dark","font_size":"big","tab_width":8}` -> defaults + one `Parse` warning), for `null`
  (`{"version":null,"theme":null}`), for duplicate keys (serde derive rejects them: "duplicate field
  `font_size`"), and for an empty file. This matches the stated contract ("malformed file falls back
  to defaults with a recorded warning"), so it is a robustness observation, not a contract breach.
- **Repro:** as above; the user's valid `theme`/`tab_width` are silently discarded.
- **Expected:** ideally the invalid field alone falls back to its default, keeping the rest.
- **Actual:** the whole document resets.
- **Fix:** if field-level recovery is wanted, parse to `serde_json::Value` first and deserialize each
  known field separately, collecting per-field warnings. Otherwise pin the all-or-nothing behavior
  with an explicit test so it stays deliberate. Duplicate-key rejection is good and should be tested.

### F-AR-007 - `Config::save`/`to_json` do not normalize, so they can persist a document `load` rejects (S4, confidence: high)

- **Evidence:** `config.rs:266-283` serialize `self` directly; only `normalized()` removes non-finite
  values, and callers are trusted to have run it. serde_json writes non-finite floats as `null`.
- **Repro (probe):** `Config { font_size: f32::NAN, .. }.to_json()` ->
  `"font_size": null`; `save` returns `Ok(())`; `Config::load` of that file returns defaults with
  `Parse { error: "invalid type: null, expected f32" }`.
- **Expected:** a save never writes a settings file the next launch cannot load.
- **Actual:** the public API can persist an unloadable config (the app path normalizes first, so this
  is a host/API trap, not a reached UI path).
- **Fix:** normalize inside `save`/`to_json` (or return `Result` from `to_json` and reject non-finite),
  and add a save->load round-trip test over NaN/infinity/out-of-range values.

### F-AR-008 - The seeded randomized test's oracle is largely self-referential and its hit/composition assertions are vacuous (S4, confidence: high)

- **Evidence:** `tests/settings.rs:417-506`. `expected` comes from `config.normalized()` - the same
  function the app calls (`432`, `434`) - and the palette assertion uses `Palette::for_choice`
  (`449-453`), the same dispatch the app uses, so a wrong clamp bound or a swapped theme mapping would
  pass. Range membership is asserted independently (`435-448`), which is good. The find bar is never
  opened, so the hit loop (`475-486`) and the composition path are never exercised; `random_config`
  never generates a NaN font size, a non-1 version, or a host-installed custom palette. It does assert
  after every round, the document is unchanged, and the config JSON round-trips (`499-505`).
- **Repro:** change `MAX_FONT_SIZE` to 64 in both the clamp and the test's expectation source; the
  test still passes. Mutate `Palette::for_choice(Dark)` to return `LIGHT`; the randomized test still
  passes (only the separate palette tests catch it).
- **Expected:** the randomized test catches normalization and mapping regressions on its own.
- **Actual:** it mostly checks internal consistency.
- **Fix:** assert against hardcoded expected values per generated input (or generate valid configs
  plus explicit invalid cases with literal expectations); open find and set a composition in some
  rounds and assert non-empty hits/selection; include NaN font, versions 0/99 and a custom palette;
  after the event, save to the scratch dir and assert `Config::load` equals the app config.

### F-AR-009 - The read-only-directory save test fails when the suite runs as root (S4, confidence: high)

- **Evidence:** `tests/settings.rs:151-183` relies on `0o500` preventing writes. Root (common in CI
  containers) ignores the mode, so the save succeeds and `assert!(result.is_err())` fails.
- **Repro:** run `cargo test -p kern-shell --test settings` as root/inside a root container.
- **Expected:** the test proves the failed-save path on every host or skips itself.
- **Actual:** passes here as a normal user, fails as root.
- **Fix:** after making the directory read-only, probe whether a file can still be created; restore
  the mode and skip (or use an injected failure) when the probe succeeds.

### F-AR-010 - Every `SettingsChanged` saves and rebuilds, even when nothing changed (S4, confidence: high)

- **Evidence:** `app.rs:940-956` always pushes `Repaint` + `SaveConfig`; `win32.rs:847-887` then does a
  synchronous `config.save` (fsync + directory sync) and unconditionally recreates the GDI font, even
  for a theme-only change. A UI slider or arrow-key font-size adjustment would write the file on
  every step.
- **Repro:** send the same `Config` twice; two `SaveConfig` effects are produced.
- **Expected:** identical settings are a no-op; only the affected resource (font vs brushes) is rebuilt.
- **Actual:** redundant disk writes and font churn on the UI thread.
- **Fix:** compare the normalized config with `self.config` and early-return; in the host, rebuild the
  font only when `font_size` changed and the brushes only when the palette changed (already partly done).

## What held up

- **Parsing is panic-free and stack-safe.** Empty file, nulls, wrong types, duplicate keys, unknown
  fields, missing fields, CRLF and a 100k-deep nested unknown value were all exercised: no panic, no
  stack overflow; unknown fields are ignored, duplicates are rejected with a warning, and every
  malformed case degrades to defaults plus a specific `ConfigWarning`.
- **Path selection logic.** Windows uses only `%APPDATA%`, Unix prefers XDG then `$HOME/.config`,
  empty values count as unset, non-UTF-8 values work through `OsStr`, and paths with spaces are just
  joined. The pure-function design avoids the env-mutation race the plan worried about.
- **Atomic save.** The config reuses the tested `file::write_atomic` layer: sibling temp with a
  pid+counter name, fsync before install, rename/`ReplaceFileW`, target permissions preserved,
  symlinks resolved, temp removed on failure, and a failed install leaves the target intact.
  Concurrent saves get distinct temps; load and save share no state.
- **Theme model structure.** `Role::ALL` matches the palette fields, `Palette::color` and
  `Style::role` are total compiler-checked matches, the `marker > code > link > text` priority is
  right, built-ins are pairwise distinct in every role, and text/background plus caret/background
  contrast pass. `PaintPlan` carries the palette and `GdiPainter` has no hardcoded colors left - fills
  come from `GdiBrushes`, text from `plan.palette`.
- **Metrics seam.** `TabbedMetrics` delegates everything, overrides only tab stops with exactly the
  default contract (non-finite pen, pen on a stop, non-positive space), and folds the tab width into
  `fingerprint` so a layout cannot skip a re-measure when only stops changed. Config clamping
  (6..96, 1..32, NaN -> 16, 0 -> 1, negative/non-finite readable dropped) is applied before use, and
  `set_metrics` keeps the document, caret and selection (verified by tests and by reading
  `kern_view::EditorState::set_metrics`). The find-strip resize math is correct because
  `FindBar::editor_height` is the full client height, not the old viewport.
- **Settings event semantics.** Values are normalized before being stored or saved, built-in themes
  replace the palette while `Custom` keeps an installed one, `with_config` applies at startup without
  saving or double-rebuilding metrics, and `SaveConfig` is only produced by the settings path.
- **Degenerate inputs.** `usize::MAX` tab width (clamped to 32 through the config), NaN width (ignored
  by `Resize`/normalized away), empty documents (synthetic caret line), and NaN font sizes do not panic.
- **Gates.** Independently re-ran `cargo test -p kern-shell` (all green, including the 15 settings
  tests), clippy `-D warnings`, fmt, and the GNU-target check; the build report's claims reproduce.

## Verdict

**pass-with-findings.** No crash, no document data loss, and no common-path failure: config handling
is panic-free and the theme/metrics plumbing is structurally sound, with all five gates re-verified on
this host. The four S3 findings are edge conditions worth fixing before the theme model is called
complete - the highest value are the accessibility contrast gaps (F-AR-003) and the downgrade version
policy (F-AR-004); F-AR-001 needs a Windows bring-up to confirm but the code path is clear. The S4
findings are robustness/test-quality issues, not blockers.

Accepted limitations (documented in `build/report.md`, not counted as findings): `readable_width` is
persisted but not applied to layout; `Custom` palette colors are not persisted; there is no settings
UI; and Win32/GDI paths are only type-checked on this host. One brief-level mismatch: the brief's
objective mentions a line-ending display policy, which neither the plan nor the schema has - the plan
is the chosen approach, so this is a documented deviation, but the brief and plan should be
reconciled before the next unit builds on it. All source changes are inside the unit's file scope; the
only out-of-scope working-tree change is `.swarm/program.md`, the swarm status ledger (it contains the
KU-win-027 row), which is presumed orchestrator bookkeeping.
