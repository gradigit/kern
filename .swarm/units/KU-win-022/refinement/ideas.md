# KU-win-022 refinement ideas - after replace

Advisory brainstorm for the unit after replace / replace-all. Nothing here is committed scope.
Tags: **Recommend** (do this), **Option** (viable, decide later), **Reject** (do not do this),
**Open** (needs evidence or a product decision).

What landed in KU-win-022: `kern-view::find::{replace_all, replace_one}` (matches on the original
text, applied once, truncation reported), `Command::ReplaceAll` as one whole-document primitive edit,
the replacement row and `FindField` routing in `App`, the `Alt+R` / `Alt+A` policy, and the Win32
strip's second row. Tests pin the non-cascading semantics against a naive right-to-left model with a
seeded random oracle, one undo per replace-all, and one undo per replace-one.

Still true after it:

- The Win32 host has **never run on a real Windows box**. The replacement row, its click hit-testing
  and the `WM_SYSKEYDOWN` Alt chord flow are type-checked only.
- Replace is literal: no regex, no `$1` templates, no case-preserving mode, no replace-in-selection.
- Replace-all is capped at `DEFAULT_MATCH_CAP` (10,000) and refuses when truncated; there is no
  "replace anyway" path.
- Replace operates on Markdown **source**: matches inside hidden syntax (link targets, markers) are
  replaced too, with no separate count or warning.
- No IME, no DPI-change handling, no child `EDIT`, no DirectWrite/D2D, no menu/status bar, no
  manifest/icon, no external-change watch, no autosave.

---

## 0. What must not regress

1. **Non-cascading replace-all.** Matches are computed on the original text and each is substituted
   exactly once (`a` -> `aa` gives `aaaaaa` for three matches, never a cascade). Any new matcher
   (regex, worker, streaming) must keep this and be compared against the same naive oracle.
2. **One undo step for replace-all**, restoring the exact original text, selection range and caret;
   one undo step per replace-one. `history().undo_len()` is the assertion.
3. **The cap is explicit, never silent.** A truncated match list must refuse or confirm; a partial
   replace that claims completion is the classic bug this unit exists to prevent.
4. **Replace-one advances past the inserted text** (never re-matches its own output while later
   matches exist) and wraps.
5. **Byte ranges on char boundaries**, non-overlapping, left to right - the same contract as find
   (`find.rs` module docs).
6. **`App` decides, the host translates.** Field focus, Alt-chord policy, cap refusal and undo
   grouping stay headless and tested; `win32.rs` only maps messages.
7. **Both targets stay green** (`cargo check --workspace --target x86_64-pc-windows-gnu`, clippy
   `-D warnings` host and GNU), `kern-view` stays `#![forbid(unsafe_code)]`, fmt clean.

---

## 1. Replace follow-ups

| Item | Impact | Effort | Risk | Depends on | Call |
|---|---|---|---|---|---|
| Hidden-source policy for replace (1.1) | Med-High | M | M | a visibility helper | **Recommend next find unit** |
| Uncapped / streaming "replace anyway" (1.3) | Med | S-M | S | - | **Recommend** |
| Regex mode + `$1` templates (1.2) | Low-Med | M | M | product call, dependency | **Option** |
| Replace-in-selection | Med | S-M | S | - | **Option** |
| Case-preserving replace (1.4) | Low | M | S | - | **Option, not v1** |
| Background search worker (1.5) | Low-Med | M | M | measurement | **Option, measure first** |
| Multiline paste into the replace field | Low | S | S | child `EDIT` | **After bring-up** |
| Strip polish (1.6) | Low | S | Low | - | **Ride along** |

### 1.1 Hidden-source policy for replace

Replace runs on source, so `Alt+A` over `[text](https://example.com)` rewrites the URL the user
never sees, and a match entirely inside hidden markers has no painted span at all (`hit_spans`
drops zero-width spans; `paint.rs` documents it). Undo makes it recoverable, not obvious.

Options:

- **A. Signal + confirm (Recommended).** Before replace-all, count the matches whose unrevealed
  display width is zero across every line they cover. If any exist, do not replace: set
  `FindBar::status = "N matches, M hidden in Markdown - Alt+A again to replace anyway"` and require
  a second `Alt+A` with unchanged query/replacement (a `pending_replace_all: bool` cleared by any
  query or replacement change). The second press sends the normal command. Headless-testable,
  no matching change.
- **B. Report after (cheap variant).** Replace, then say "Replaced N (M in hidden Markdown)".
  Simpler, but the user learns after the fact.
- **C. Skip fully hidden matches.** Changes which matches are replaced versus navigated, silently
  diverges from the count the strip showed, and "hidden" flips when the caret reveals a marker.
  **Reject** unless product wants display-text semantics.
- **D. Search display text and map back.** The 021 §1.4 option B: correct UX, much more work,
  matches can no longer span blocks. **Open**, product call.

Implementation note for A: a batched helper in `kern-view` (`hidden_match_count(matches) -> usize`)
that walks matches and blocks monotonically, using `range_lines`-style geometry with `Reveal::NONE`
(the same unrevealed policy as copy, so the answer does not depend on where the caret is). Cost is
O(matches + visible lines), only on demand. A partially visible match (inside a link label) is not
hidden; only a fully hidden one counts.

### 1.2 Regex mode (and replacement templates)

- New dependency: the `regex` crate (linear time, no backreferences, pure Rust). `windows/Cargo.toml`
  is in this project's scope but a dependency is a decision (docs/dependencies.md), not a detail.
- `RegexBuilder::new(&query.text).case_insensitive(!case_sensitive)` returns byte offsets over
  `&str`: the range contract holds. Smart case is misleading in regex mode (`\S`, `[A-Z]` contain
  uppercase but mean something else): use an explicit case toggle there, keep smart case literal.
- Invalid pattern: store the compile error in `FindState` and paint "invalid pattern: ..." instead
  of a count. Never fall back to literal silently.
- Zero-width matches (`^`, `\b`, `$`): navigation over an empty range selects nothing; replace
  inserts without deleting; the replace loop must advance by one char so it terminates. This is
  the main new correctness hazard and needs the same naive-oracle treatment.
- `$1` templates only make sense with groups: expand with `Captures::expand` in regex mode only.
  Literal mode stays literal by design (already documented in the 022 report); do not grow a
  half-template syntax there.
- Multi-line matches already map through `range_lines`; the replacement field is one line, so a
  template cannot type `\n` - decide whether `\n` in a template expands or stays literal.
- **Call:** one coherent unit later (regex + templates + case toggle + error display + zero-width
  tests). Not before bring-up; not while hidden-source semantics are undecided.

### 1.3 Uncapped / streaming "replace anyway"

Today the shell refuses replace-all when `FindState::truncated()`; `Command::ReplaceAll` itself
still replaces only the first 10k matches (`state.rs::replace_all` passes `DEFAULT_MATCH_CAP`).
That is the right default, but a user who means it has no path.

- `find.rs::search` already special-cases `cap == usize::MAX` (no cap+1 probe), so uncapped
  matching exists; the cost is the `Vec<Range<usize>>` (16 bytes per match) and the output string.
- A streaming variant `replace_all_streaming(text, query, replacement, limit)` can reuse the scan
  loops, append to the output as it goes, never materialize the match vector, and stop at a hard
  safety limit (e.g. 1M matches or an output-size bound) so `a` -> `aaaa...` cannot balloon memory
  silently. Undo still stores the whole old and new text (the one-edit design), so streaming saves
  the match table, not the history: state that honestly.
- Shell: second `Alt+A` (or a "Replace anyway" confirmation) when truncated, reusing 1.1's pending
  flag machinery; status reports the final count and whether the limit stopped it.
- **Recommend** as a small follow-up to 1.1; it removes the only path where an explicit user action
  is impossible.

### 1.4 Case-preserving replace

`foo` -> `bar` matching `Foo` gives `Bar` (or `FOO` -> `BAR`) - a nicety for identifiers and
acronyms. Per-match case analysis (lower / upper / title / mixed) is easy for ASCII and subtle for
Unicode. **Option, not v1**; literal replacement is a documented contract and the added policy
needs its own tests, not a rider.

### 1.5 Background search worker

The KMP rewrite made a 3.8 MB query ~0.3-0.5 ms (wiki S20), so the worker is not justified yet.
The remaining replace-specific costs are `replace_one`'s full rescan after each replacement and
replace-all's several whole-document copies - both are one deliberate action, not per-keystroke.
**Measure first** (a `kern-bench` find/replace scenario, §2.6); keep 021 §1.3's version-tag design
for when a 10 MB+ document says otherwise.

### 1.6 Small polish

- Replace-one clears `status` instead of saying "Replaced 1 match"; the strip could show the same
  message replace-all does (short-lived, cleared on the next query change).
- Replacement identical to the matched text: `replace_source` records no edit (removed == inserted)
  while `find.state` has already advanced - so Ctrl+Z undoes the *previous* edit. Either skip the
  advance when nothing changed, or say "no change" in the strip. Small, but it is an undo surprise.
- `Escape` after a replace keeps the current selection (the pre-find one is invalidated by the
  revision check). That is the documented contract; keep it but consider a "restore anyway" only
  if users complain.
- The replacement field has no clipboard and no caret keys (same hand-rolled editor limits as the
  query); the child `EDIT` (§2.1) fixes both.

---

## 2. The next major gaps

### 2.1 Bring-up validation - still the top risk

The host has never run on Windows. Every host path is type-checked; the replacement row, its
click hit-testing (`app.rs::handle_mouse`), the Alt chords (`key_from_vk` on `WM_SYSKEYDOWN`) and
the GDI strip layout are unvalidated. `smoke-windows.ps1` exists but only launches, sleeps 3 s and
closes; CI (`.github/workflows/windows.yml`) builds and tests but never runs it.

- First run should be the **release** binary: `main.rs` only sets `windows_subsystem = "windows"`
  in non-debug builds, so a debug launch opens a console - expected, but confusing if unplanned.
- Improve the smoke: wait for `MainWindowHandle != 0` instead of a blind sleep, assert the title is
  `stress-test.md - Kern`, close, expect exit 0. Add an opt-in `-UiSmoke` (AppActivate + SendKeys +
  clipboard round-trip + Ctrl+S + clean title) and a `-Matrix` checklist mode - the 021 ideas'
  4.3 sketch is still the right one, now with replace rows.
- **Recommend:** do this before any further host-facing unit; see §3 for the first-session list.

### 2.2 Packaging

No `build.rs`, no `.rc`, no manifest, no icon: `WNDCLASSW.hIcon` is null and the exe has no version
info. The release is not a product yet.

- `windows/crates/kern-shell/build.rs` embedding `kern.rc`: icon, `VERSIONINFO` from
  `CARGO_PKG_VERSION`, `kern.manifest` (PerMonitorV2 dpiAwareness, `longPathAware`, Win10/11
  `supportedOS` GUIDs; common-controls v6 only when a later control needs it - a plain `EDIT`
  does not).
- Caveat: this Linux box has no `windres`, so embedding for the GNU target breaks `cargo check
  --target x86_64-pc-windows-gnu`. Embed only when `CARGO_CFG_TARGET_ENV == "msvc"` (CI's release
  build is MSVC on windows-latest), or install mingw binutils and keep the GNU check resource-free.
- No `.ico` exists in the repo: export 16/32/48/256 from the macOS artwork.
- Release: portable zip (`Kern.exe` + README + LICENSE) with SHA-256 first; WinGet after the first
  release; Inno Setup when associations/start menu matter; MSIX only when auto-update is real.
  Unsigned until there is a certificate - say SmartScreen will warn in the release notes.
- `windows.yml` builds the release exe but uploads no artifact; add the zip artifact.
- `windows/README.md` does not exist: write the build/run/smoke/bench roster in it.

### 2.3 DPI

`SetProcessDpiAwarenessContext(PerMonitorV2)` runs at startup and `GdiFont::new` scales the font with
`GetDpiForWindow`, but there is no `WM_DPICHANGED`: after a monitor move the font, line heights,
strip height and scrollbar stay at the old scale. `kern-layout` has no `set_metrics` today
(`metrics()` is a getter only), so the seam is new API.

- Innermost first: `LayoutEngine::set_metrics` (invalidate slots) -> `EditorState::set_metrics`
  (keep caret/selection/scroll, settle, clamp) -> `App::set_metrics`.
- Host: `WM_DPICHANGED` -> `SetWindowPos` to the suggested rect -> recreate `GdiFont` ->
  `set_metrics` -> invalidate; scale `WM_GETMINMAXINFO`; the strip scales with the metrics.
- Headless test with a taller `MockMetrics`: text unchanged, caret source offset kept, selection
  survives, scroll re-clamps, paint heights change.
- **Recommend** immediately after packaging: small, cross-crate, and laptops/multi-monitor are the norm.

### 2.4 IME (IMM32)

`EditorState::composition` and `Command::SetComposition` exist, but `EditOutcome` has no
`composition_changed` flag, the paint plan has no composition field, and the host has no
`WM_IME_*` handling at all (`windows-sys` does not even enable the IMM feature). Without it, CJK
input is at best accidental.

- Headless first: `EditOutcome.composition_changed` + `needs_repaint`; composition spans on
  `LinePaint` (provisional text underlined, caret after it) via `TextMetrics::advance`; tests.
- Host: `WM_IME_STARTCOMPOSITION` / `WM_IME_COMPOSITION` / `WM_IME_ENDCOMPOSITION`, `ImmGetContext`,
  `ImmGetCompositionStringW` (`GCS_COMPSTR`, `GCS_RESULTSTR`), commit as `Event::Text`,
  `ImmSetCompositionWindow` / candidate window at the caret minus scroll on every change.
- Guard `WM_CHAR` while composing; which of `WM_CHAR` / `WM_IME_CHAR` fires is **Open** until a real
  IME is in front of it.
- Bigger unit (new API surface across view/paint/host); schedule after bring-up + DPI.

### 2.5 Renderer

The paint plan is renderer-neutral (`TextRun` carries text, width and a semantic `Style`), which is
the right seam; the GDI backend is the weak part:

- `paint_frame` creates a compatible DC + bitmap on every `WM_PAINT` - cache the back buffer.
- `line_runs` measures every char per paint via `TextMetrics::advance` - add an advance cache for
  non-ASCII.
- Baseline handling (`text_y = line.y + line.baseline - metrics.ascent()`) and chrome (quote bars,
  bullets, code backgrounds) as plan data.
- Shaping (clusters, font fallback, itemization) belongs in the plan builder, never the painter;
  DirectWrite/D2D comes last, after a Windows box judges the GDI output. The current GDI font is
  one monospace family (Consolas), so shaping is not urgent, only correctness for non-ASCII.

### 2.6 Benchmark harness

`kern-bench` is the claim-safe harness over the portable core; the shell has no benchmark of its
own and there is no `windows/benchmarks/` archive or README.

- Add find/replace rows: `find_matches` over the 3.8 MB fixture (ASCII/Unicode, 1-char/5-char,
  cap/no cap), `replace_all` capped and streaming, `replace_one` with a rescan.
- `KERN_LATENCY_LOG=<path>` in the host: timestamp at input dispatch -> `EndPaint`, one CSV row
  (`input_to_paint_us, paint_us, lines, bytes`), off by default.
- `windows/scripts/bench-windows.ps1`: release build, `kern-bench --json --save-baseline`, then
  `--baseline`; record environment (OS build, CPU, RAM, DPI, power plan, VM/battery); write
  `windows/benchmarks/<timestamp>-<host>/{MANIFEST.md, environment.json, core.json, console.log}`.
- Claim rules: never compare across machines/sessions/DPI; pin commit + fixture hash + release
  profile; p50/p95/p99 with N >= 50 for published numbers; no CI perf gating on shared runners.
- Backlog: `kern-bench cli_contract::json_combines_with_save_and_compare_baseline` is still
  timing-flaky under load (`.swarm/program.md`) - fix it with a huge `--threshold` in a small
  harness-maintenance unit; it is excluded from the Windows CI test lane.

---

## 3. Before it is genuinely usable on a real Windows machine

Blocking, roughly in order:

1. **Bring-up.** Run it once, fix what breaks. Nothing host-side can be trusted before this.
2. **Packaging basics**: manifest (DPI + long paths), icon, version info, zip. A raw `cargo` binary
   is not a product.
3. **DPI-change handling** - laptops and multi-monitor setups are the norm.
4. **IME (IMM32)** - without it a large share of Windows users cannot type.
5. **Data safety**: external-change watch with conflict prompts, and a crash-recovery/autosave
   story. An editor that loses work is not usable regardless of features.

Expected soon after: menu bar + status bar (there is no menu at all today - find is Ctrl+F only),
the find bar's child `EDIT` (mouse, caret keys, clipboard, IME for the query/replacement fields),
renderer R1, a theme/dark mode, file associations + recent files, accessibility (UIA - decide
consciously, later).

### The first Windows session should test

Launch & window:
- Release exe, no console; title `stress-test.md - Kern`; open via the dialog and via argv.
- Resize, maximize, wheel, scrollbar thumb/page/line; caret visible only when focused; Alt+Tab
  away and back (undo run seals on focus loss).

Editing:
- ASCII typing; an astral char (the surrogate-pair path in `WM_CHAR`); Backspace/Delete/Enter.
- Click/drag/double/triple-click selection; drag-autoscroll.
- Copy/cut/paste round-trip against Notepad; Ctrl+C with a collapsed selection must not wipe the
  clipboard.
- Open/Save As dialogs; dirty `*` title; close prompt save/discard/cancel; Ctrl+S with no path.
- Encoding round-trip: a UTF-16 LE file and a CRLF file, edit, save, verify bytes; the lossy-decode
  warning path.
- A keyboard layout with AltGr (e.g. German) - the `WM_CHAR` vs `WM_SYSKEYDOWN` split is exactly
  what `key_from_vk`'s `ctrl ^ alt` rule exists for.

Find/replace (this unit's host half):
- Ctrl+F, type, Enter, Shift+Enter, Escape restores; click editor vs strip and back.
- Ctrl+H, Tab between fields, Enter in each, `Alt+R`, `Alt+A`.
- A one-char query on the 3.8 MB fixture: the truncation refusal message, then a real replace on
  a narrow query; one Ctrl+Z restores.
- Resize while the strip is open (one row and two rows); the strip's painted rows, focus marker
  and click hit-testing at 100% and at 150% DPI.

Scale:
- The 3.8 MB fixture: open time, typing latency, find latency, replace-all time.
- IME attempt with whatever IME is installed - record what happens, do not assume.

---

## 4. macOS parity for Windows v1: settings/theme/outline/mermaid/math/images

| Feature | Where the Windows build stands | v1 call |
|---|---|---|
| Theme / dark mode | `Theme` is a fixed light palette in `gdi.rs`; no settings system | **Near-term, cheap**: dark mode is expected on Windows; a fixed light theme is acceptable for the first release |
| Settings | Nothing persists; no config file or dialog | **Defer the dialog**, but a minimal settings file is justified as soon as a second setting (theme, font size, find persistence) exists |
| Outline | No side panel, no splitter | **Not v1**: it needs a panel layout and a document model of headings; useful but large |
| Images | Widgets paint as `U+FFFC`; no image decoding or painting anywhere | **Not v1 as rendering**; in v1 decide the placeholder policy (alt text?) so pasted images are not silent boxes |
| Math | No math layout engine | **Not v1**: needs a TeX-subset layout engine or a rendered-image fallback; paint source/placeholder for now |
| Mermaid | Needs a JS runtime or a Mermaid renderer | **Reject for v1**: it contradicts the no-WebView identity or drags in a huge dependency |

The macOS features that matter most for Windows v1 are the ones users touch every minute: correct
typing (IME), correct text size (DPI), correct file safety, and a find/replace bar you can click.
Decorative rendering (math, mermaid, images) is where the Windows build can be honestly behind.

---

## 5. Next units ranked

Scores 1-5: impact = product value, effort = cost (5 = most), risk = chance of subtle bugs or
rework. Ratio = impact / (effort + risk). Ties by impact.

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **Windows bring-up + smoke/UI matrix** | 5 | 1 | 1 | 2.50 | Unrun host; every later host unit gets cheaper after one session |
| 2 | **Packaging basics** - manifest, icon, version, zip + sums, CI artifact | 3 | 2 | 1 | 1.00 | Makes bring-up test a real app and declares PerMonitorV2 |
| 3 | **DPI metrics seam + WM_DPICHANGED** | 3 | 2 | 1 | 1.00 | Small cross-crate API; needs a second monitor to validate |
| 4 | **Replace follow-ups**: hidden-source confirm + replace-anyway | 3 | 2 | 2 | 0.75 | Headless; finishes this unit's open ends |
| 5 | **Renderer R1** - baseline, advance cache, back buffer, chrome | 4 | 3 | 2 | 0.80 | Needs a Windows screen to judge |
| 6 | **External change watch + conflict policy** | 3 | 2 | 2 | 0.75 | Data safety |
| 7 | **Autosave / crash recovery** | 3 | 2 | 2 | 0.75 | Data safety; one persistence scheduler |
| 8 | **Menu bar + status bar** | 3 | 3 | 1 | 0.75 | Discoverability; no menu exists |
| 9 | **Benchmark archive + latency log + flaky-test fix** | 2 | 2 | 1 | 0.67 | Backs every claim; script + docs |
| 10 | **Child EDIT find strip** | 3 | 2 | 3 | 0.60 | Focus routing; do it on Windows |
| 11 | **Match map at the client edge** | 2 | 1 | 1 | 1.00 | Plan-data only; large-doc find navigation |
| 12 | **IME (IMM32)** | 4 | 4 | 4 | 0.50 | Essential for CJK; needs an IME host |
| 13 | **Regex + templates** | 2 | 3 | 3 | 0.33 | New dependency; product call |
| 14 | **Images / math / mermaid rendering** | 3 | 5 | 3 | 0.38 | Renderer-heavy; post-v1 |

### Recommended next 2

1. **Windows bring-up.** Still unexecuted, and it is now the cheapest way to de-risk every host
   claim in this project - including this unit's Alt chords and replacement row. If no Windows box
   is available, say so and skip to #2.
2. **Packaging basics.** Small, mostly host-independent, and it turns bring-up from "run a cargo
   binary" into "run the app": manifest, icon, version info, zip with a hash, and a CI artifact.
   DPI-change handling is the immediate follow-up (the manifest it lands with is the one that
   declares PerMonitorV2).

The replace follow-ups (hidden-source confirm, replace-anyway) are worth a small unit after that,
but they are polish next to a host that has never run.

---

## 6. Open questions

1. Hidden matches: confirm before replacing (A), report after (B), or search display text (D)?
   What does macOS Kern do?
2. Uncapped replace: second `Alt+A` confirmation, a strip button, or leave the cap absolute?
3. Regex: wanted at all? `$1` templates only in regex mode? Case toggle semantics?
4. Replace-in-selection: is the current selection a natural replace scope, or is that a later
   multi-cursor concern?
5. Preserve case: is it worth the Unicode policy, or ASCII-only?
6. Bring-up: is there a Windows box/VM available now, and can the session be interactive?
7. Packaging: MSVC release in CI vs the GNU cross-check; where does the `.ico` come from?
8. DPI: validate with a real second monitor or a simulated DPI change in tests only?
9. Is IME a v1 requirement or the first post-v1 unit? (It changes the ranking above.)
10. After replace-all, should Escape restore the pre-find selection anyway (the document may have
    changed), or is keeping the current selection the contract?
