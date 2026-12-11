# Adversarial review - KU-win-031 (quick open + list overlay + recent files)

- **Unit:** KU-win-031
- **Reviewer:** adversarial reviewer subagent
- **Date:** 2026-12-11
- **Tree:** `main` @ `074e708` plus the uncommitted KU-win-031 changes
- **Read:** `windows/crates/kern-shell/src/{overlay,config,app,paint,gdi,win32}.rs`,
  `windows/crates/kern-shell/tests/quick_open.rs` (+ the adapted
  `file_lifecycle`, `repro`, `settings` tests), and
  `.swarm/units/KU-win-031/{brief.md,plan.md,build/report.md}`
- **Method:** line-by-line read, then probes compiled against the checked-out
  sources under `.swarm/scratch/KU-win-031/review-probe/` (never `/tmp`; repo
  sources untouched), plus re-running the gates.
- **Gates re-run on this tree:** `cargo test -p kern-shell` (pass, incl. the 18
  quick-open tests), `cargo build --release` (pass), `cargo check --workspace
  --target x86_64-pc-windows-gnu` (pass, pre-existing windres warning),
  `cargo clippy --workspace --all-targets -- -D warnings` (pass),
  `cargo fmt --all -- --check` (clean).
- **Severity:** S1 = critical (data loss / security / crash in normal use);
  S2 = major (user-visible wrong behaviour); S3 = minor (edge-case bug or
  robustness gap); S4 = nit (cosmetic / documentation / policy oddity).

## Findings

### F-AR-001 - S2 - Reopening the overlay can select (and open) a stale row

- **Confidence:** high (verified at both the overlay and the app level)
- **Where:** `src/overlay.rs:113-120` (`open_with`), `src/overlay.rs:251-267`
  (`refilter`)
- **Evidence:** `open_with` replaces `items` and sets `selected = 0`, but
  `refilter` first reads `selected_item()` from the *old* `filtered` list and
  uses that old index against the *new* items:
  ```rust
  fn refilter(&mut self) {
      let keep = self.selected_item().map(|item| item.id.clone()); // stale index -> new items
      ...
  }
  ```
  Probe output (`review-probe/reopen_probe.rs`):
  ```
  filtered before cancel = [9]
  selected after reopen = Some(9) (expected Some(0))
  selected item after reopen = Some("new9")
  accept after reopen = Some("new9")
  ```
  App-level probe (`review-probe/app/probe3.rs`, 10 existing recents):
  ```
  filtered while typing = [9] selected = Some(0)
  reopened selected = Some(9) (expected Some(0))
  reopened selected id = Some("recents/file-09.md")
  ```
- **Repro:** open quick open over 10 recents, type a query that leaves one
  match at row 9, Escape, Ctrl+P. The overlay reopens with row 9 selected;
  Enter opens the 10th recent instead of the first. (Same after accepting an
  item: the query/filtered list survives the close.)
- **Expected:** reopening starts at row 0 with an empty query (the documented
  "first row selected", `ListOverlay::new`/`open_with` contract).
- **Actual:** the selection is `position(new_items[old_filtered[0]].id)` -
  row 9 in the repro - so an immediate Enter opens the wrong file.
- **Fix:** clear `filtered` (or pass `keep = None`) before `refilter` in
  `open_with`, e.g. `self.filtered.clear();` before `self.selected = 0;`, or
  compute the empty-query filter directly. Add a unit test that reopens after a
  non-empty filter, and an app test that reopens after filtering.

### F-AR-002 - S3 - A coalesced sheet save can overwrite recents persisted while the sheet was open

- **Confidence:** high (verified)
- **Where:** `src/app.rs:2599-2603` (`flush_config_save`), `src/app.rs:1527-1529`
  (`pending_config_save = Some(self.config.clone())`), `src/app.rs:2707-2711`
  (`persist_recents`)
- **Evidence:** while the settings sheet is open, a setting change stores a
  snapshot in `pending_config_save`. If a file is then opened or saved, recents
  change and `persist_recents` writes the *current* config immediately. Closing
  the sheet later flushes the *older* snapshot, which still has the old recents,
  and the host writes it last. Probe (`review-probe/app/probe2.rs`):
  ```
  B: SaveConfig payloads in order = [["b.md"], []]
  B: in-memory recents after close = ["b.md"]
  ```
- **Repro:** Ctrl+, (sheet), change one setting, Ctrl+O and open a file, Escape
  (close the sheet). The config file ends up without the just-opened file; the
  app still has it in memory until exit.
- **Expected:** the last `SaveConfig` carries the recents the app holds.
- **Actual:** the oldest pending snapshot is written last, silently dropping
  the recents entry from disk.
- **Fix:** in `persist_recents`, refresh the pending snapshot (e.g.
  `if let Some(pending) = self.pending_config_save.as_mut() { pending.recent_files.clone_from(&self.config.recent_files); }`)
  before emitting the save, or make `flush_config_save` write the current
  `self.config` (every sheet change is already applied to it). Add a test for
  open-while-sheet-open.

### F-AR-003 - S3 - Recents dedupe is a string heuristic, not a canonical path

- **Confidence:** high (verified; the policy is documented)
- **Where:** `src/config.rs:412-430` (`recent_key` / `recent_key_for`)
- **Evidence:** `recent_key` only unifies separators, drops a trailing
  separator and (on Windows) lowercases. Probe:
  ```
  recent_key("/notes/a.md")     = "/notes/a.md"
  recent_key("/notes/./a.md")   = "/notes/./a.md"
  recent_key("/notes/x/../a.md")= "/notes/x/../a.md"
  recent_key("a.md")            = "a.md"
  recent_key("./a.md")         = "./a.md"
  ```
  The brief's AC asks for "dedupe by canonical path"; `C:\a` vs `c:/a` does
  dedupe on Windows, but dot segments, relative vs absolute, drive-relative
  (`C:a` vs `C:\a`) and `\\?\C:\a` vs `C:\a` do not. On Unix the separator
  unification can also merge two genuinely different names (`a\b.md` vs
  `a/b.md`), and `remember_recent` stores `to_string_lossy`, so a non-Unicode
  path is stored lossily and may never exist() again.
- **Repro:** open `notes/a.md` from a shell (relative), then the same file from
  the dialog (absolute) - two quick-open rows for one file.
- **Expected (per brief):** one entry per file.
- **Actual (per docs):** one entry per matching *string* key.
- **Fix:** at least lexically normalize (`.`/`..` components, drive prefix,
  verbatim prefix) before keying; full `canonicalize` is I/O and fails for
  missing files, so keep it out of `recent_key` but consider canonicalizing
  when the path exists. Document the remaining gap in `Config::recent_files` if
  the heuristic stays.

### F-AR-004 - S3 - `move_page` can panic on i64 overflow in debug builds

- **Confidence:** high (panic reproduced)
- **Where:** `src/overlay.rs:209-221` (`move_page` -> `move_by_i64`)
- **Evidence:** `move_page` saturates the page delta to `i64::MAX`, then
  `self.selected as i64 + delta` overflows when `selected > 0`:
  ```
  selected before = Some(1)
  thread 'main' panicked at overlay.rs:220:25: attempt to add with overflow
  ```
  (with `-C debug-assertions=on`; a release build wraps to an in-range index).
  The app never reaches it (`overlay_page` passes `capacity <= 10` and pages
  ±1), but `ListOverlay::move_page` is public.
- **Repro:** `overlay.move_by(1); overlay.move_page(i32::MAX, usize::MAX);`
- **Expected:** a total, in-range movement (the method is documented as
  wrapping).
- **Actual:** debug panic; release wraps to a value that is not the intended
  modulo.
- **Fix:** `(self.selected as i64).saturating_add(delta).rem_euclid(len)` (or
  clamp `page_rows`/`pages` first). Add a test with saturated arguments.

### F-AR-005 - S4 - The query row's `> ` marker is not part of the elision budget

- **Confidence:** high (arithmetic; the GDI painter is type-checked only)
- **Where:** `src/app.rs:2965-2972` (query elision), `src/gdi.rs:810-813`
  (draws `"> {query}"` plus a right-aligned count)
- **Evidence:** the app elides the query to `content - count_width - gap`, but
  the GDI draws a two-character marker before it and the count is right
  aligned. Probe at 400x240 with a 40-char query:
  ```
  query_len=40 query_w=320 marker_w=16 count="0/1" count_w=24
  drawn query ends at 336; count starts at 328; overlap=8
  ```
  So the count paints over the last character of a full-budget query (one
  monospace cell here). The row labels do reserve the marker; the query row
  does not.
- **Repro:** 400px window, open quick open, type a 40+ character query.
- **Expected:** query and count never overlap.
- **Actual:** 8px overlap when the query fills its budget (worse at narrow
  widths).
- **Fix:** subtract `metrics.run_advance("> ")` from the query budget (or put
  the marker into `OverlayPaint.query` so the plan owns all drawn text).

### F-AR-006 - S4 - `OverlayQueryChanged` bypasses the control-character filter

- **Confidence:** high (verified)
- **Where:** `src/app.rs:2792-2795` (`overlay_set_query`) vs `src/app.rs:2797-2812`
  (`overlay_append_text`)
- **Evidence:** the key/text path drops control characters because "the query
  is one line"; `Event::OverlayQueryChanged("a\nb")` stores the newline
  verbatim. Probe:
  ```
  D: query="a\nb" painted="a\nb"
  ```
- **Repro:** `app.handle(Event::OverlayQueryChanged("a\nb".into()))` while quick
  open is open.
- **Expected:** the query is a single line, as on the text path.
- **Actual:** a multi-line query reaches the filter and the paint plan.
- **Fix:** filter `is_control` in `overlay_set_query` (or in
  `ListOverlay::set_query`, so every path agrees).

### F-AR-007 - S4 - Unicode case-insensitive matching has more gaps than the documented `İ`

- **Confidence:** high (verified)
- **Where:** `src/overlay.rs:299-317` (`subsequence_match`)
- **Evidence:** matching is per-string `to_lowercase` without normalization or
  full case folding. Probe:
  ```
  subsequence_match("Σ", "ΟΣ") = None   // query -> "σ", haystack -> "ος" (final sigma)
  subsequence_match("cafe", "café") = None
  subsequence_match("é", "e\u{301}") = None
  ```
  The module docs call out `İ` but not final sigma or NFC/NFD.
- **Repro:** filter for `Σ` over an item named `ΟΣ`.
- **Expected (reasonable filter):** a match.
- **Actual:** no match.
- **Fix:** document these cases explicitly, and/or normalize to NFC (and use a
  simple fold table) before matching.

### F-AR-008 - S4 - Page movement wraps by the full page, so a list shorter than a page moves by a remainder

- **Confidence:** medium (policy judgement; the wrap is documented)
- **Where:** `src/overlay.rs:205-221` (`move_page`), `src/app.rs:2820-2823`
  (`overlay_page` passes `capacity`)
- **Evidence:** `move_page(1, capacity)` is `+capacity mod len`:
  ```
  3 items, page 10 -> selected = Some(1)
  5 items, page 10 -> selected = Some(0)
  6 items, page 10 -> selected = Some(4)
  10 items, page 10 -> selected = Some(0)
  ```
  With the whole list visible PageDown does nothing (5/10 items) or jumps by an
  arbitrary remainder (3/6 items).
- **Repro:** open quick open over 6 rows at 400x240 (capacity 6), PageDown.
- **Expected:** no movement when everything already fits one page (or a
  consistent "last page" clamp).
- **Actual:** +4 rows for 6 items, 0 for 5 items.
- **Fix:** use `page = capacity.min(len.saturating_sub(1)).max(1)` before
  wrapping, or special-case `len <= capacity` as a no-op.

## What held up

- **Filter:** empty query = all in input order; no matches = empty list;
  case-insensitive subsequence; `/` and `\` interchangeable in both directions;
  the empty-query order is not re-sorted; the rank key
  `(start, label len, label, id)` is total and deterministic. The unit seeded
  test (40 rounds x 60 ops) checks an independent oracle after every op, and a
  1M-char query/haystack probe is linear and panic-free.
- **Selection:** clamped after every filter change; sticky by id while the
  item still matches; wrap at both ends; no-op with no rows; accept on an empty
  list does nothing and keeps the overlay open; cancel reports once. Huge
  `move_by` deltas stay in range (only F-AR-004's saturated positive page
  overflows).
- **Recents:** MRU insert, dedupe by key (separator + Windows case), cap 20,
  normalization of hand-edited files, JSON round trip, missing files kept in
  the config but filtered from the list once at open, recorded on open and on
  save (Save As included), persisted only when the list changed. Read-only
  configs keep the entry in memory and emit no save (probe E:
  `saves=false in-memory=["c.md"]`).
- **Modal stacking:** sheet > quick open > find is enforced in `handle` and
  matches the host's key routing: sheet swallows Ctrl+P and the overlay events,
  quick open captures the find keys and unfocuses the bar without closing it,
  Ctrl+, opens the sheet above, Escape unwinds strict LIFO. Mouse/wheel/
  scrollbar/clipboard/find events are captured while a modal is open; the
  scrollbar is re-synced. IME composition is cancelled at the host while a
  modal is open and tracked/dropped in the app; the hand cursor is suppressed.
- **OpenPath:** accept emits `Effect::OpenPath(id)` and closes; the host's
  `Event::OpenPath(Some)` round trip keeps the dirty guard, title and recents
  working; cancel emits no `OpenPath`; opening any document clears the overlay;
  a failed open shows the error, leaves recents untouched and the overlay
  already closed.
- **Paint:** rows/counts/selection/messages agree with the overlay state;
  geometry stays in the client at 40x30 .. 900x700; the row window follows the
  selection; details are elided to half the content width; the panel is clipped
  in GDI; every text/fill pair the overlay uses is covered by the palette
  contrast test.
- **Gates:** all five commands are green on this tree (see the header), and the
  build report's claims about test counts, rounds and limitations match the
  code I read.
- **Scope:** the source changes are confined to `windows/crates/kern-shell/**`;
  `.swarm/program.md` is orchestrator bookkeeping, not builder output.

## Coverage gaps / notes

- No test reopens the overlay after a non-empty filter (would catch F-AR-001),
  none combines the sheet's coalesced save with a document open (F-AR-002),
  and none calls `move_page` with saturated arguments (F-AR-004).
- The app seeded test's invariant "exactly one selected paint row when the
  overlay is non-empty" assumes `capacity > 0`; at a degenerate window the
  paint deliberately has no rows, so the invariant would be wrong there (the
  geometry test does cover small sizes, just not that assertion).
- The GDI overlay drawing is type-checked only on this host; F-AR-005 comes
  from the plan/draw arithmetic, not from an executed pixel test.
- The query is append/pop only (no cursor, no mid-query edit); IME composition
  over it is dropped (both documented).
- While quick open is open, Ctrl+F is swallowed - it refocuses the find bar only
  after quick open closes, so one sentence of the build report is easy to
  misread (the layering itself is consistent).
- `recent_items` does existence checks on the UI thread when quick open opens;
  a dead network path can block Ctrl+P (inherent to the documented
  filter-at-open policy).
- No wiki/log entry is in the tree; the OKF contract's ship=update gate may
  want one when this unit is committed (the unit scope denies it, so the
  orchestrator should decide).

## Verdict

**pass-with-findings.** The unit implements the brief and its gates are
honestly green, but F-AR-001 (stale selection on reopen, can open the wrong
file) and F-AR-002 (recents silently lost from disk after a sheet-coalesced
save) should be fixed before acceptance; F-AR-003 and F-AR-004 are documented or
unreachable today but cheap to harden. F-AR-005..008 are polish.
