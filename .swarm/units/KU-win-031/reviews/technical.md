# KU-win-031 technical review: generic list overlay + quick open + recent files

Reviewer role: technical reviewer (read-only) · Date: 2026-12-11
Repository: `~/Projects/kern` (changes uncommitted on top of `074e708`)

Reviewed: `windows/crates/kern-shell/src/{overlay,config,app,paint,gdi,win32,lib}.rs`, the new
`tests/quick_open.rs`, the brief/plan/build report, and the KU-win-030 technical review for the
expected depth. Severity is the impact if the finding is real (Critical/High/Medium/Low);
confidence is how sure I am it is real (High/Medium/Low).

**Summary: no correctness defect found.** Nine low-severity findings: one small paint overlap, one
acceptance-criterion deviation in recents identity, two test gaps, two API/reuse gaps, one routing
maintainability hazard, one privacy omission and two imprecise report claims. The overlay is a
clean headless state machine, the filter policy is documented and tested against an independent
oracle, and every gate I re-ran passes.

## Verification I ran (not taken from the report)

All in `windows/` unless noted:

| Check | Result |
|---|---|
| `cargo build --release` | exit 0 |
| `cargo test --workspace --no-fail-fast` | exit 0: 66 suites, **974 passed**, 0 failed, 4 ignored (the report says 974 too; its suite count is 67, see F-TR-009) |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` | clean |
| `cargo check --workspace --target x86_64-pc-windows-gnu` | clean (only the pre-existing `windres` warning) |
| `cargo fmt --all -- --check` | exit 0 |

The full test log is at `.swarm/scratch/KU-win-031/review/workspace-test.log`.

Scope note: `git status` shows `.swarm/program.md` modified and `windows/.swarm/` untracked. The
ledger edit is the orchestrator recording KU-win-030's commit and this unit's status, and
`windows/.swarm/` is older-unit scratch - neither is this build's change. Every change the build
made is inside the unit's OWN scope.

## Findings

### F-TR-001 - The query row can overlap the right-aligned count

- **Severity**: Low · **Confidence**: High
- **Evidence**: `app.rs:2966-2972` (the query is elided to `content_width - count_width - gap`),
  `app.rs:2975` (`marker_width` is computed but used only for row labels at `app.rs:2992`),
  `gdi.rs:811` (the painter draws `"> "` + query at the left), `gdi.rs:813` (the count is drawn
  right-aligned at the same y).
- **Expected**: `marker + query + gap + count <= content width`, like the rows, whose label budget
  already subtracts the marker, the gap and the detail width (`app.rs:2992`).
- **Actual**: the query budget ignores the two-character marker the painter adds, so a long
  (elided) query can extend `marker_width - gap` pixels - 8 px with `MockMetrics` - into the
  count. Short queries never show it, so no test catches it.
- **Fix**: subtract `marker_width` from the query budget (or draw the marker outside the query
  string), carry the formatted count in `OverlayPaint` instead of re-formatting it in GDI, and add
  a paint-plan test with a long query pinning the four widths inside the content width.

### F-TR-002 - Recents identity is lexical normalization, not the brief's canonical path

- **Severity**: Low · **Confidence**: High
- **Evidence**: `.swarm/units/KU-win-031/brief.md:24` ("dedupe by canonical path");
  `config.rs:405-430` (`recent_key`: separator unification, trailing separator, Windows lowercase
  only, no filesystem access); `config.rs:390-402` (`remember_recent` keys on it);
  `.swarm/units/KU-win-031/build/report.md:90-97` (documents `recent_key` but never states the
  deviation from the acceptance criterion).
- **Expected**: one entry per file, or an explicit documented decision to key lexically.
- **Actual**: `C:\notes\a.md` and `C:\notes\.\a.md` (also a symlink, an 8.3 short name or a mapped
  drive vs UNC) are two entries; only the same spelling with different separators/case dedupes.
- **Fix**: state the choice in the report - it is defensible, since `canonicalize` is I/O, fails
  for missing files and returns `\\?\` verbatim paths that should not be displayed or reopened -
  and optionally resolve `.`/`..` lexically before keying.

### F-TR-003 - The read-only "never saves recents" path has no test

- **Severity**: Low · **Confidence**: High
- **Evidence**: `app.rs:2707-2711` (`persist_recents` skips the save when `config_read_only`);
  `report.md:100` claims it ("never for a read-only settings file"); `tests/quick_open.rs` has no
  read-only case (the sheet's read-only behavior is tested at `tests/settings_sheet.rs:667`).
- **Expected**: a quick-open test that with the config marked read-only an open still updates the
  in-memory recents and emits no `SaveConfig`.
- **Actual**: untested; deleting the `!self.config_read_only` condition would keep the suite green.
- **Fix**: add the test (`set_config_read_only(true)`, `Event::Open`, assert the recents moved and
  no `Effect::SaveConfig` was produced).

### F-TR-004 - `the_recent_list_is_capped_and_deduped_by_key` never reaches the duplicate

- **Severity**: Low · **Confidence**: High
- **Evidence**: `tests/quick_open.rs:398-404`; `config.rs:437-441` (the normalization loop breaks
  as soon as `kept.len() == MAX_RECENT_FILES`).
- **Expected**: the separator-spelled duplicate is merged: the length stays at the cap and the
  first spelling is kept.
- **Actual**: the list is already at the cap when the duplicate is appended at the end, so
  normalization stops before examining it; the assertion passes because of the cap alone. (The
  key rule itself is covered by `config.rs:680-704`.)
- **Fix**: put the alternate spelling at index 1 of a short list and assert the length and the
  surviving spelling.

### F-TR-005 - Layer precedence is encoded twice; a new overlay event can bypass the sheet

- **Severity**: Low · **Confidence**: High
- **Evidence**: `app.rs:1151-1184` (the sheet branch then the overlay branch, both gated by
  `modal_captures`), `app.rs:1187-1198` (a hand-written block list of the five `Overlay*` events),
  `app.rs:3603-3627` (`modal_captures` deliberately excludes them).
- **Expected**: one place decides which layer owns an event.
- **Actual**: keys/text are routed by branch order, but the dedicated overlay events are routed by
  a second list; a new `Event::Overlay*` variant that is not added there would act on quick open
  while the settings sheet is open. There is no such variant today.
- **Fix**: route every overlay-owned event through the overlay branch and check the sheet inside
  it, or add one `modal_target(&Event) -> Option<Layer>` used by both branches.

### F-TR-006 - `ListOverlay` cannot replace items without resetting the query and selection

- **Severity**: Low · **Confidence**: High
- **Evidence**: `overlay.rs:113-120` (`open_with` is the only item replacement and clears both the
  query and the selection); `overlay.rs:36-48` (the selection policy docs).
- **Expected**: reusable for dynamic pickers - headings or commands that are rebuilt while the
  list is open.
- **Actual**: correct for a static snapshot (quick open), but any caller refreshing items loses
  the user's query and target.
- **Fix**: add `set_items(Vec<ListItem>)` that replaces the items and refilters without touching
  the query (`refilter` already preserves the selection by id).

### F-TR-007 - `with_config` discards recents recorded by a constructor open

- **Severity**: Low · **Confidence**: High
- **Evidence**: `app.rs:731-732` and `app.rs:811` (`App::open` records the file), `app.rs:1072-1084`
  (`with_config` replaces the config wholesale), `app.rs:1098-1105` (`with_loaded_config` calls
  it). The shipped host is unaffected: it uses `App::new` + `with_loaded_config` and opens through
  `Event::Open` (`win32.rs:758`, `win32.rs:161`).
- **Expected**: either a documented ordering rule or a merge.
- **Actual**: `App::open(...).with_loaded_config(loaded)` silently loses the just-opened file from
  recents (a later `SaveConfig` would then write the loaded list without it).
- **Fix**: document that the config must be installed before opening, or merge the in-memory
  recents into the incoming config.

### F-TR-008 - Recents keep full local paths with no clear or opt-out, and the report does not say so

- **Severity**: Low · **Confidence**: High
- **Evidence**: `config.rs:107-114` (stored in the user config), `app.rs:807-811` and
  `app.rs:1289-1292` (recorded on every open and save), `settings_sheet.rs:57` (no recents row);
  `report.md:242-256` (the limitations omit it).
- **Expected**: at least a privacy note - every file ever opened leaves its full path in a
  plaintext config that may be synced or shared - ideally a way to clear it.
- **Actual**: silent retention; the only way to remove entries is editing `config.json` by hand.
- **Fix**: document it, and consider a "clear recent files" command or a settings row in a later
  unit.

### F-TR-009 - Two small report claims are imprecise

- **Severity**: Low · **Confidence**: High
- **Evidence**: `report.md:128` ("Ctrl+F refocuses it") vs `app.rs:2877-2878`: while quick open is
  open Ctrl+F is swallowed by the overlay; the refocus works only after it closes.
  `report.md:200` ("67 test suites") vs the current run's 66 `test result` lines (62 test binaries
  + 4 doc-test suites; the 974 passed match exactly).
- **Expected**: statements that hold exactly.
- **Actual**: as above.
- **Fix**: reword the Ctrl+F sentence ("after quick open closes") and correct or define the suite
  count.

## Strengths

- **Clean headless split.** `ListOverlay` owns no geometry and draws nothing - just items, query,
  ranked order, selection and lifecycle - so the whole policy is testable on this host, and the
  app turns it into a paint plan. `open` lives in the overlay itself, so the app holds one value
  instead of an `Option` plus a state machine.
- **Filter policy is documented and tested at the boundaries.** Empty query keeps input order; no
  matches empty the list; separators match both ways; Unicode lowercase (not full folding) is
  stated; the rank key ends in the id, making the order total. The module tests cover each
  tie-break, and the seeded test checks the implementation against a deliberately naive,
  independent oracle and a from-scratch rank computation (40 rounds x 60 operations).
- **Recents policy is layered and backward compatible.** `serde(default)` keeps old files loading,
  `CONFIG_VERSION` stays 1, `normalized()` cleans hand-edited files on load and save, `recent_key`
  takes the platform as a parameter so the Windows and Unix rules are both tested on one host,
  missing files stay in the config but are filtered once at open time (never per keystroke), and
  the MRU/dedupe/cap rules are unit- and integration-tested.
- **Modal routing is coherent and preserves the old layers.** `modal_captures` is the single event set, the
  sheet is checked before quick open, quick open takes focus from the find bar without closing
  it, Ctrl+, stacks the sheet above it, file shortcuts keep working, and closing the sheet
  resumes the overlay - all exercised by `modal_stacking_sheet_over_quick_open_over_find`.
- **IME and cursor handling are deliberate.** A live composition is cancelled before the overlay opens
  and its later commit is tracked and dropped; the Win32 host cancels IME while any modal is open
  and suppresses the hand cursor over links beneath it.
- **Paint plan is the geometry owner.** The app computes the panel, row window (centered,
  clamped), elision and messages; GDI only fills, frames, draws and clips to the panel, with the
  overlay painted between the find strip/status and the sheet, using palette roles (no hardcoded
  colors) and the same surface treatment as the sheet.
- **The open round trip reuses the dirty guard.** Accept closes the overlay and emits
  `Effect::OpenPath`; the host answers with `Event::OpenPath`, so discard confirmation, title,
  save-point and recents all follow the existing path - and any successful open closes the
  overlay.
- **Tests are independent and reasonably strong.** Scratch directories are per-invocation
  (`pid` + counter), so parallel runs cannot collide; the 18 integration tests cover every named
  acceptance item; and the seeded host replay (10 rounds x 80 events) asserts recents validity,
  document stability under an open modal, and paint/state agreement.
- **Honest report.** The limitations (keyboard-only rows, dropped IME over the query, per-item
  lowercase allocations, no full case folding, lossy non-Unicode paths, no portable golden) match
  what the code does, and every gate claim I re-ran holds.

## Open questions (not findings against this unit)

1. **Canonicalization** (F-TR-002): key lexically, canonicalize when the file exists, or just
   document the string policy?
2. **Live overlay refresh**: a save while the overlay is open updates the config but not the
   snapshot the overlay shows; should it refresh (and keep the selection by id)?
3. **Empty message**: with no items at all and a non-empty query it says "No matching files";
   should the `total == 0` case always say "No recent files"?
4. **Query editing**: no caret or Delete, and Ctrl+V is swallowed - is append/pop enough for a
   filter, or should paste into the query work?
5. **Wheel over the overlay** does nothing; should it move the selection (the list is windowed)?
6. **Row clicks**: the report already asks whether a click should select/accept a row.
7. **Cross-platform recents**: a config written on Windows stores lowercased keys; on Unix those
   entries display and reopen lowercase. Intended for a shared/synced config?

## Verdict

**Accept.** Every acceptance gate I re-ran passes (release build, 974 workspace tests, GNU check,
GNU and host clippy, fmt), and the overlay/filter/recents/routing design is coherent and genuinely
headless-tested. All findings are low severity: F-TR-001 is a small paint overlap worth fixing in
the next polish unit, F-TR-003/004 are test gaps, F-TR-005/006/007 are API and maintainability
improvements, F-TR-002/008/009 need a documentation or product decision. None blocks the unit.
