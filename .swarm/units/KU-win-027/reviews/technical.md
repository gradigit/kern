# KU-win-027 technical review

Unit: KU-win-027 - Settings + theme model: Config persistence, palettes, font size via the metrics seam
Role: technical reviewer (read-only; scratch under `.swarm/scratch/KU-win-027/`)
Date: 2026-12-11
Base: 35d52d9 (KU-win-026); the unit's changes are uncommitted in the working tree.

Scope reviewed: `windows/crates/kern-shell/src/{config,theme,metrics,app,paint,gdi,win32,lib}.rs`,
`windows/crates/kern-shell/tests/settings.rs`, the golden test and both goldens, the
`Cargo.toml`/`Cargo.lock` changes, and `.swarm/units/KU-win-027/{brief,plan,build/report}.md`.

## Verification performed

Environment: Linux, rustc 1.94.0, target `x86_64-pc-windows-gnu` installed. Logs under
`.swarm/scratch/KU-win-027/`.

| Check | Result |
|---|---|
| `cargo test -p kern-shell --test settings` | pass (15) |
| `cargo test -p kern-shell` | pass (all suites, 0 failed) |
| `cargo test --workspace --no-fail-fast` | pass, exit 0: **823 passed, 0 failed** (58 `test result` lines) |
| `cargo build --release` | pass |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` | clean |
| `cargo check --workspace --target x86_64-pc-windows-gnu` | pass (only the pre-existing `windres` warning) |
| `cargo fmt --all -- --check` | clean |

The report's gate list reproduces. The only tracked change outside the unit's OWN scope is
`.swarm/program.md` (the orchestrator's ledger, not the builder's).

## Findings

### F-TR-001 - Text drawn over find highlights fails contrast in dark and high-contrast; the high-contrast active match is effectively invisible

- Severity: medium · Confidence: high
- Evidence: `windows/crates/kern-shell/src/theme.rs:138-167` (palettes), `theme.rs:279-298` (the contrast test checks only text/background and caret/background), `windows/crates/kern-shell/src/gdi.rs:573-583` (active hit filled behind the text), `gdi.rs:593` (text painted with `plan.palette` text color on top).
- Expected: the contrast test's claim ("readable in every built-in theme") covers every foreground/background pair the painter actually composes: text over selection, find hit, active hit and find bar, and the caret over those too.
- Actual (WCAG ratios computed from the palette values): dark `text #d4d4d4` on `find_active #b8860b` = **2.20:1**; high-contrast `text #ffffff` on `find_active #ffff00` = **1.07:1**; high-contrast text on `find_hit #808000` = **4.20:1**; high-contrast caret `#ffff00` on `find_active #ffff00` = **1.00:1**. The active match's glyphs are unreadable in high contrast and below AA in dark. (Light selection against the background is also only 2.94:1.)
- Fix: choose highlight colors that keep `text` at >= 4.5:1 (or invert/outline the active hit instead of filling it), and extend the contrast test to the composed pairs above so this cannot regress.

### F-TR-002 - A newer-version file is re-saved with its own version after an older build dropped the fields it did not know

- Severity: low · Confidence: high
- Evidence: `windows/crates/kern-shell/src/config.rs:69-70` (`version` is an ordinary field), `config.rs:250-255` (newer version warns and loads known fields), `config.rs:266-276` (`save` serializes `self`, version included).
- Expected: a save stamps the schema the writer actually emits (`CONFIG_VERSION`), so a future v2 build sees "written by v1" and can migrate; or a newer file is never overwritten in place.
- Actual: the build report documents (`build/report.md:248-249`) that a v99 file loads best-effort and is written back as v99 after the unknown v99 fields were dropped - so v99 later trusts a file that is no longer v99-shaped. A `version: 0` file is also accepted with no warning or migration.
- Fix: set `version = CONFIG_VERSION` when normalizing/saving (or refuse to save a file whose version is newer, e.g. keep a backup); add a test that a newer file saved back reports the supported version.

### F-TR-003 - One unknown enum value resets the whole config to defaults

- Severity: low · Confidence: high
- Evidence: `windows/crates/kern-shell/src/config.rs:237-247` (any serde error is defaults + `Parse`), `windows/crates/kern-shell/src/theme.rs:65-79` (`ThemeChoice` has no unknown fallback).
- Expected: forward compatibility per field, like unknown fields: an unknown theme name falls back and the other settings survive.
- Actual: `{"theme":"solarized","font_size":20}` is a parse error: font size, tab width and readable width all reset to defaults (a warning is shown, but the next save persists the loss). Adding a theme in a newer Kern makes an older build discard everything else in the same file.
- Fix: a custom `Deserialize` for `ThemeChoice` that maps unknown names to `Custom` (or a catch-all variant), plus a test.

### F-TR-004 - `SettingsChanged` discards normalization warnings and saves a config it may not have applied

- Severity: low · Confidence: high
- Evidence: `windows/crates/kern-shell/src/app.rs:940-956` (`_warnings` discarded; `SaveConfig(config)` emitted unconditionally), `windows/crates/kern-shell/src/metrics.rs:32-37` (`with_config` may return `None`).
- Expected: the app applies the config or reports why not - `ConfigWarning` has `Display` and the host already has `Effect::ShowWarning`.
- Actual: a clamped/dropped value is silent, and when `ConfigMetrics::with_config` returns `None` the app keeps the old metrics but still stores and saves the new config, so the session and the file disagree until restart. The build report notes the `None` case (`build/report.md:241-243`) but the event/app docs do not.
- Fix: emit `Effect::ShowWarning` for the normalized warnings; if the metrics cannot be rebuilt, keep the old config (or save only the applied values) instead of persisting an unapplied one.

### F-TR-005 - After a settings change the app and the host each rebuild their own font; a failed host rebuild is silent

- Severity: low (Windows-only, type-checked) · Confidence: high
- Evidence: `windows/crates/kern-shell/src/gdi.rs:390-398` (`ConfigMetrics for CachingMetrics<GdiMetrics>` rebuilds a private `FontInner` via `with_font_size`), `gdi.rs:326-336` (`with_font_size` uses the old metrics' DPI), `windows/crates/kern-shell/src/win32.rs:847-887` (the host then builds a second `FontInner` with `new_at`, DPI from `GetDpiForWindow`, and ignores failure at `win32.rs:860-862`), `gdi.rs:5-12` (the module doc says one font per variant measures and paints).
- Expected: as at startup and on the DPI path, measurement and painting share one font family, and a failed rebuild is reported or rolled back.
- Actual: two independent `FontInner`s (two memory DCs, eight `HFONT`s) per window after a change; if either creation fails the layout and the painted glyphs silently disagree. The DPI used by the two paths can also differ.
- Fix: rebuild the app metrics from the host font (like `WM_DPICHANGED` does) instead of having the app rebuild its own, or carry the new font/metrics in the effect; report failure instead of `if let Some(font)`.

### F-TR-006 - The plan's palette and the painter's retained brushes are two copies with no enforced invariant

- Severity: low · Confidence: high
- Evidence: `windows/crates/kern-shell/src/paint.rs:243-245` ("every color a painter needs is resolved from it by `Role`, never hardcoded in the backend"), `windows/crates/kern-shell/src/gdi.rs:539,557,569,583,628,638` (fills use `GdiBrushes`), `gdi.rs:593` (text uses `plan.palette`), `windows/crates/kern-shell/src/app.rs:737-743` (`set_palette` notifies nobody), `windows/crates/kern-shell/src/win32.rs:863-886` (brushes catch up only on `SaveConfig`).
- Expected: the palette in the plan and the palette the brushes were built from are the same, or the painter checks it.
- Actual: a `set_palette` call, or a failed `GdiBrushes::new` (the warning keeps the old brushes), leaves text in the new palette and background/selection/caret fills in the old one - nothing detects it. `PaintPlan::hit_color` is used only by tests; GDI fills hits from brushes.
- Fix: store the palette in `GdiBrushes` and `debug_assert_eq!(plan.palette, brushes.palette)` in `GdiPainter::paint`, and make a palette change flow through one host path.

### F-TR-007 - `CONFIG_DIR_NAME` is documented as platform-dependent but only the Unix branch uses it

- Severity: nit · Confidence: high
- Evidence: `windows/crates/kern-shell/src/config.rs:348-353` (the constant says "case differs by platform: `Kern` on Windows, `kern` on Unix") vs `config.rs:333` (Windows hardcodes `"Kern"`).
- Expected: one source for the directory name, or a constant documented as Unix-only.
- Actual: the constant's value is `"kern"` and its doc claims a platform behavior it does not implement.
- Fix: add `CONFIG_DIR_NAME_WINDOWS` (or a `config_dir_name(platform)` function) and use it in both branches.

### F-TR-008 - A relative `XDG_CONFIG_HOME` produces a config path relative to the working directory

- Severity: nit · Confidence: high
- Evidence: `windows/crates/kern-shell/src/config.rs:322-346` (`set` filters only empty values).
- Expected: per the XDG base-directory spec, a relative `XDG_CONFIG_HOME` is invalid and must be ignored (falling back to `~/.config`).
- Actual: `XDG_CONFIG_HOME=foo` resolves to `foo/kern/config.json` under the process CWD, so the app reads/writes a different file depending on where it was launched.
- Fix: `value.filter(|v| !v.is_empty() && Path::new(v).is_absolute())` for the XDG variable; add a test.

### F-TR-009 - Seeded randomized test: several color assertions restate the implementation, and the `Custom` rounds never see a custom palette

- Severity: nit · Confidence: high
- Evidence: `windows/crates/kern-shell/tests/settings.rs:418-506`; e.g. `:469-473` asserts `plan.style_color(style) == plan.palette.color(style.role())`, which is exactly `PaintPlan::style_color`'s definition (`paint.rs:258-261`), and `:457-458` asserts `plan.palette == *app.palette()`, a copy of app state. `random_config` (`:398-415`) includes `ThemeChoice::Custom`, but no custom palette is installed, so `Palette::for_choice(Custom) == LIGHT` makes the assertion pass trivially.
- Expected: an oracle independent of the code under test.
- Actual: the test is still valuable for the finiteness/monotonicity/document/config-round-trip invariants and 40 random documents, but the color checks cannot catch a wrong `role()` mapping beyond what the golden already pins.
- Fix: install a distinctive custom palette in some rounds, assert hit/selection colors against explicit palette constants per theme, and keep the identity assertions as secondary.

### F-TR-010 - The failed-save test assumes a non-root process

- Severity: nit · Confidence: medium
- Evidence: `windows/crates/kern-shell/tests/settings.rs:151-183` (chmods the directory to `0o500` and expects the save to fail).
- Expected: the test is meaningful on any Unix CI.
- Actual: as root (common in containers) a `0o500` directory is still writable, so `result.is_err()` fails. Passes here.
- Fix: skip when running as root, or provoke the failure in a way permissions cannot bypass (e.g. a target whose parent is a regular file).

### F-TR-011 - `readable_width`'s schema doc reads as functional although nothing applies it

- Severity: nit · Confidence: high
- Evidence: `windows/crates/kern-shell/src/config.rs:77-78` ("The maximum text column width in pixels, or `None` for full width") vs no consumer outside `config.rs` and its tests; the build report admits it at `build/report.md:234-237`.
- Expected: a persisted field either works or its doc says it is reserved for a later unit.
- Actual: only the report discloses it; a reader of the API docs would expect a hand-edited value to center the text.
- Fix: state "not applied yet" in the field doc (or warn on load) until the follow-up unit implements it.

## Documented-limitation audit

- **`readable_width` (persisted, unimplemented)**: honestly documented in the report (`build/report.md:234-237`); the rustdoc gap is F-TR-011. Not a correctness risk since no UI can set it yet.
- **Custom palette not persisted**: documented three times - `theme.rs:9-13`, the `Custom` variant's doc (`theme.rs:77-78`), and the report (`build/report.md:110-113, 238-240`). Startup resolving `Custom` to the light baseline is stated explicitly. Honest.
- **Line-ending display policy omitted**: the brief's objective names it, the plan's schema does not, and the report says so (`build/report.md:244-245`). This is a scope reduction recorded in the plan/report rather than silently dropped - acceptable, but it is the one brief item with no implementation.
- **Mock tab stops / `ConfigMetrics` requirement**: documented (`build/report.md:241-243`); the shaped test double implements the trait (`tests/shaped.rs:111-116`).

## Strengths

- **The config layer is small, typed and failure-tolerant.** `ConfigWarning` is an enum with a `Display` for every variant and a test that renders all of them; `load` never fails; clamping is separate from parsing; `#[serde(default)]` covers missing fields and unknown fields are ignored by default. Save reuses the existing atomic writer (fsync, rename/`ReplaceFileW`) instead of inventing a second one.
- **Platform path selection is a pure function** over platform plus the three variables, so Windows and Unix rules are both tested on any host without mutating the process environment, and empty values are treated as unset.
- **The theme model is genuinely total.** `Role::ALL`, `Palette::color` and `Style::role` are exhaustive matches - a new role or style is a compile error, not a default color - and the precedence (marker > code > link > text) is documented and tested. Contrast uses the real WCAG luminance formula, anchored against known values.
- **The metrics seam is the right shape.** `ConfigMetrics` keeps the app metrics-agnostic, `TabbedMetrics` delegates every `TextMetrics` method and only overrides tab stops and the fingerprint, and folding the tab width into the fingerprint is exactly what prevents `LayoutEngine::set_metrics` from skipping a tab-only re-measure. `GdiMetrics::fingerprint` includes font identity plus measured geometry.
- **The settings event preserves editing state:** caret offset, selection head and document survive `set_metrics` (tested), the find strip resizes and the editor viewport is re-applied, and the scrollbar reconciles through the normal post-event path.
- **The paint plan carries the palette** and the goldens pin all 12 role colors, so a palette change is a deliberate golden diff; the golden diffs here are exactly one palette line each.
- **Test breadth is good for the size:** 15 integration tests plus unit tests in each new module, a real failed-save test, a 40-round seeded randomized test over random Markdown and random settings.
- **The report is honest about its limits**: the headless-vs-Windows split is explicit, and the version policy, save-failure UX and mock tab stops are listed as open questions rather than glossed over.
- **All five ACs are met** as written (release build, GNU check, the listed tests, clippy/fmt on host and GNU, files inside OWN scope).

## Verdict

**APPROVE WITH CHANGES.**

The config/theme/metrics design is sound and all ACs pass, but before the themes become user-visible:

- fix F-TR-001 (the high-contrast active match is 1.07:1 text contrast; extend the contrast test to composed pairs);
- decide F-TR-002 (version written back), F-TR-003 (unknown enum value wipes the file), F-TR-004 (silent warnings/unapplied saves) and F-TR-005 (two fonts after a settings change, silent failure);
- F-TR-006 through F-TR-011 are hardening and cleanup.
