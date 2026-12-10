# KU-win-029 technical review

Unit: KU-win-029 - Link handling + status line
Role: technical reviewer (read-only; scratch under `.swarm/scratch/KU-win-029/`)
Date: 2026-12-11
Base: ed8cdda (KU-win-028); the unit's changes are uncommitted in the working tree.

Scope reviewed: `windows/crates/kern-view/src/{state,lib}.rs`, `windows/crates/kern-view/tests/links.rs`,
`windows/crates/kern-shell/src/{app,status,paint,gdi,win32,lib}.rs`, `windows/crates/kern-shell/tests/{links,status}.rs`,
the diff of the other touched tests and goldens, and `.swarm/units/KU-win-029/{brief,plan,build/report}.md`.
The KU-win-028 technical review was read for the conventions and the follow-up context it established.

## Verification performed

Environment: Linux, rustc 1.94.0, target `x86_64-pc-windows-gnu` installed.

| Check | Result |
|---|---|
| `cargo test -p kern-view --test links` | pass (7) |
| `cargo test -p kern-shell --test links --test status --test paint_plan_golden` | pass (11 + 9 + 2, 2 golden regenerators ignored) |
| `cargo test -p kern-shell` | pass (all suites, 0 failed) |
| `cargo test --workspace --no-fail-fast` | **897 passed, 0 failed, 4 ignored across 62 suites** - the report's totals reproduce exactly. The first run reported one failed target (not captured; the `kern-bench` timing flake is the only known pre-existing one, `.swarm/program.md:11`); `cargo test -p kern-bench` and the full workspace rerun are green |
| `cargo build --release` | pass |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` | clean |
| `cargo check --workspace --target x86_64-pc-windows-gnu` | pass (only the pre-existing `windres` warning) |
| `cargo fmt --all -- --check` | clean |
| Scratch probes (`tr-probe`, release) | 7 probes: mouse routing, save repaint, email heuristic, tiny client, `link_at`/`status_info` cost - output in `.swarm/scratch/KU-win-029/tr-probe-output.log` |

Only the orchestrator's `.swarm/program.md` is modified outside the unit's OWN scope, and `windows/.swarm/`
is pre-existing untracked scratch (KU-win-023 era), as the report says. Every AC is met at the model level;
the one place where the visible status does not follow is the post-save paint (F-TR-002), and the findings
below otherwise cover behavior the ACs do not name.

## Findings

### F-TR-001 - Bottom chrome is not excluded from mouse routing: the status row edits the document

- Severity: medium - Confidence: high
- Evidence: `windows/crates/kern-shell/src/app.rs:1519-1575` (`handle_mouse`; the `Down` arm computes a
  caret from any client point), `app.rs:1520-1540` (the find-strip branch claims **every** `y` at or below the
  viewport, not just the strip's own height), `windows/crates/kern-layout/src/hit.rs:77-110` and
  `src/summary.rs:103-120` (a `y` past the document clamps to the last line, `x` to that line's width).
  Probe: `.swarm/scratch/KU-win-029/tr-probe-output.log:7-11`.
- Expected: the status line is chrome, like the find strip - a click on it does nothing to the document,
  and Ctrl+click on it opens no link.
- Actual: without the find bar, a click on the status row places the caret at the last line (probe:
  `caret 0 -> 26`) and Ctrl+click emits `OpenUrl("https://x.example")` when the clamped offset lands in a
  link (probe line 8). With the find bar open, a click on the status row is treated as a find-strip click
  and focuses the query/replace field (probe line 11), because the branch is `mouse.y >= strip_y` rather
  than `strip_y <= mouse.y < strip_y + strip_height`.
- Fix: bound the find-strip region by `strip_y + find_strip_height()`, and ignore (or route to a future
  status action) clicks with `mouse.y >= self.state.viewport_height()` when the find bar is closed. Add a
  test for both.

### F-TR-002 - A successful save does not repaint: the status row keeps the old dirty marker and path

- Severity: low - Confidence: high
- Evidence: `windows/crates/kern-shell/src/app.rs:1081-1116` (`Event::Saved` updates `dirty`, `path` and
  `file_meta` but pushes no `Effect::Repaint`), `app.rs:1184-1212` (`report_state_changes` only adds
  `SetTitle`/`SetScrollInfo`/`SetFindStrip`), `app.rs:2224-2271` (`begin_save` pushes only `Effect::Save`).
  Probe: `.swarm/scratch/KU-win-029/tr-probe-output.log:18` - after `Saved` the effects are
  `[SetTitle("save-repaint.md - Kern")]` and nothing else.
- Expected: the status row (`*` marker, file path) reflects the save on the next frame.
- Actual: `SetWindowTextW` updates the caption but does not invalidate the client, so the status row shows
  `*path` until some later event happens to repaint. Same for the path after Save As. The content
  accessors are correct; only the paint is stale, which is why `tests/status.rs:66-86` (it reads
  `status_info()` directly) cannot see it.
- Fix: push `Effect::Repaint` in the `Saved` arm (and after the queued Save As path switch). A test can
  assert the effect list.

### F-TR-003 - `open_url_for` turns any `local@domain.tld` destination into an allowed `mailto:`

- Severity: low - Confidence: high
- Evidence: `windows/crates/kern-shell/src/app.rs:2831-2838` (`open_url_for`), `app.rs:2844-2853`
  (`looks_like_email` only requires one `@`, a dot in the domain and no whitespace),
  `app.rs:1643-1649` (the upgraded URL is what the allowlist sees). Probe:
  `.swarm/scratch/KU-win-029/tr-probe-output.log:13-15`:
  `"logo@2x.png" -> "mailto:logo@2x.png" allowed=true`, same for `assets/icon@2x.png` and `notes@home.md`.
- Expected: a relative file destination is refused ("no scheme"); only an email autolink becomes `mailto:`.
- Actual: a link to `logo@2x.png` (a common @2x image name) launches the mail client instead of being
  refused. `tests/links.rs:205-221` only checks `a@b` (no dot) and `docs/readme.md` (no `@`).
- Fix: gate the upgrade on the construct being an autolink - the `LinkInfo` text equals the destination for
  `<user@example.com>`, but not for `[icon](logo@2x.png)` - which means passing the `LinkInfo` (or the
  text) into the policy instead of only the destination string. At minimum, reject `/` and `\` in the local
  part and add the `logo@2x.png` case to the tests.

### F-TR-004 - `link_at` is re-parsed from scratch per WM_SETCURSOR (8.6 ms per MB, per mouse move)

- Severity: low (medium on large documents) - Confidence: high for the cost, medium for the UX impact
- Evidence: `windows/crates/kern-shell/src/win32.rs:483-504` (the hand cursor calls
  `source_offset_at` + `link_at` on every `WM_SETCURSOR`), `windows/crates/kern-view/src/state.rs:484-501`
  (a fresh one-entry `InlineCache` and a full block inline parse per call; the `LinkInfo` is then cloned),
  `app.rs:1553-1560` (a Ctrl+click parses twice: once for the check, once inside `link_click`).
  Probe: `.swarm/scratch/KU-win-029/tr-probe-output.log:23` - a 1 MB single paragraph costs
  **8.58 ms per `link_at` call** in a release build (ordinary paragraphs are negligible).
- Expected: pointer feedback is cheap enough to run on every mouse move, or cached between moves.
- Actual: on a pasted wall of prose (one block) the cursor hit test costs ~8.6 ms per move; a multi-MB
  block would be several times that, making the hand cursor visibly laggy. The report
  documents the recompute (`build/report.md:144-146`) as "a cache would help if profiling ever shows it";
  this is that measurement.
- Fix: keep the last `(offset, Option<LinkInfo>)` - or a retained `InlineCache` - on the host/app and only
  re-query when the offset or the document revision changes; pass the resolved link into `link_click` to
  avoid the double parse.

### F-TR-005 - The hand-cursor hit test can use a stale pointer position and ignores the modal sheet

- Severity: nit - Confidence: medium (message ordering is not verifiable on this host)
- Evidence: `windows/crates/kern-shell/src/win32.rs:483-504` (uses `host.mouse`), `win32.rs:465-481`
  (only `WM_MOUSEMOVE` updates it), `win32.rs:101` and `:763` (initialized to `(0, 0)`); `app.rs:1626-1628`
  (`source_offset_at`).
- Expected: the cursor reflects the link under the pointer right now.
- Actual: WM_SETCURSOR carries no coordinates, so after a wheel scroll, a resize or a jump of the pointer
  (and possibly for the move being processed, depending on WM_SETCURSOR/WM_MOUSEMOVE ordering) the hit
  test uses the previous position; the hand cursor can be wrong until the next move. While the settings
  sheet is open (modal), the hand still appears over the links underneath it.
- Fix: query `GetCursorPos` + `ScreenToClient` in WM_SETCURSOR (or update `host.mouse` there from that),
  and skip the link test while `settings_open()`.

### F-TR-006 - The Latin-1 encoding check scans the whole document on every status computation

- Severity: low - Confidence: high
- Evidence: `windows/crates/kern-shell/src/app.rs:873-887` (`status_info` calls `file_meta`), `app.rs:759-783`
  (`file_meta` -> `effective_encoding`, which walks every char of the buffer when the stored encoding is
  Latin-1), `app.rs:890-897` (`status_paint` runs it per frame). Probe:
  `.swarm/scratch/KU-win-029/tr-probe-output.log:26` - **2.52 ms per `status_info` on a 1 MB Latin-1 file**
  (release). UTF-8/UTF-16 documents return immediately.
- Expected: per-frame chrome work is independent of document size.
- Actual: a Latin-1 document pays a full-buffer scan on every paint (and every `status_info` caller).
- Fix: cache the "Latin-1 still fits" result keyed by `index().revision()`, or recompute it only on
  open/edit/save (the places that already call `file_meta`).

### F-TR-007 - The status row's right group has no width budget: it can paint over the file item

- Severity: low - Confidence: high for the overlap, medium for exact pixels
- Evidence: `windows/crates/kern-shell/src/gdi.rs:757-773` (left item at `left+8`; the joined rest drawn
  right-aligned), `gdi.rs:884-893` (`draw_right` measures and draws at `right - width` with no clamp),
  `windows/crates/kern-shell/src/status.rs:24` (64-char path budget) and `:79-91` (position, selection,
  encoding, eol and the message are one right group).
- Expected: left and right groups never overprint each other; the row degrades by eliding.
- Actual: the refusal message alone is ~75 chars (~600 px at 8 px/char) and the 64-char path ~512 px, so in
  a 400-800 px window the right group starts left of the file item's end and draws over it. `IntersectClipRect`
  only keeps text inside the row. The 64-char path budget can exceed a small window by itself.
- Fix: measure the left item, give the right group `rect.right - 8 - left_end` and elide/truncate each
  right value (or the message first) with the frame metrics before drawing.

### F-TR-008 - At a tiny client height the find strip and the status row overlap

- Severity: nit - Confidence: high
- Evidence: `windows/crates/kern-shell/src/app.rs:2140-2147` (viewport clamps at 0),
  `app.rs:890-897` (status keeps `min(status_height, client_height)`, bottom-anchored),
  `windows/crates/kern-shell/src/paint.rs:206-234` (the find strip is placed at the viewport height),
  `windows/crates/kern-shell/src/gdi.rs:559-564` (the paint extent sums all three heights).
  Probe: `.swarm/scratch/KU-win-029/tr-probe-output.log:20` - client 20: viewport 0, find `y=0 h=28`,
  status `y=0 h=20`.
- Expected: with less room than the two strips need, one of them is clipped/shifted, not overlapped.
- Actual: the find strip and the status row occupy the same pixels (the status paints last and hides the
  strip's lower half); the GDI extent (48 px) exceeds the 20 px client.
- Fix: allocate the remaining client height between the strips in one place (status first at the bottom,
  the find strip gets `min(strip_height, remaining)`), or hide the status row while the client is too small.

### F-TR-009 - Several tests use the code under test as their oracle

- Severity: nit - Confidence: high
- Evidence: `windows/crates/kern-shell/tests/status.rs:73-76` (expected `file_label` is
  `elide_middle(...)` - the same function), `tests/status.rs:133-173` (expected viewport heights and
  strip height are `app.status_height()`), `tests/find.rs:219-228`, `tests/replace.rs:42-85`,
  `tests/app.rs:101-105`, `tests/editing.rs:296-308` (same pattern).
- Expected: at least one test pins the status height independently (MockMetrics line height + a literal
  padding), so a zero/wrong status height fails.
- Actual: if `status_height()` returned 0, the "viewport shrinks" test would still pass
  (`200 - 0`, rect height 0, bottom 200); only the paint golden would catch it. The elision integration
  test cannot catch an elision bug at all (the unit tests in `status.rs:213-233` can).
- Fix: in `tests/status.rs`, assert `status_height() == app.state().metrics().line_height() + 4.0` once and
  use that literal in the geometry assertions; assert a concrete elided path, not `elide_middle(path)`.

### F-TR-010 - Coverage gaps around the new interaction surface

- Severity: nit - Confidence: high
- Evidence: `windows/crates/kern-shell/tests/links.rs` (no `LinkClick` while a sheet is open, no message
  clearing on document open), `tests/status.rs` (no status-row mouse test - the F-TR-001 bug is invisible
  to the suite), no test for the tiny-client stacking (F-TR-008) or the `logo@2x.png` upgrade (F-TR-003).
- Expected: the new chrome's hit region and policy edges are covered like the find strip's are
  (`tests/find.rs:151`, `tests/replace.rs:445` click inside the strip).
- Actual: the suite is strong on content and viewport math (the seeded replay has independent position,
  selection and per-block link oracles) but blind to the bottom-strip routing and the email heuristic.
- Fix: add the four tests named above; they are small and each pins a real decision.

### F-TR-011 - API/cleanup nits: duplicated policy text, untyped items, owned link clones

- Severity: nit - Confidence: high
- Evidence: `windows/crates/kern-shell/src/app.rs:1651-1655` (the refusal message hardcodes
  "http, https and mailto") vs `app.rs:2791` (`ALLOWED_LINK_SCHEMES` - a second representation);
  `windows/crates/kern-shell/src/status.rs:79-91` + `gdi.rs:760-770` (the painter silently assumes
  `items[0]` is the file); `windows/crates/kern-view/src/state.rs:484-501` (`link_at` clones
  `LinkInfo`; the plan at `.swarm/units/KU-win-029/plan.md:4` promised `Option<&LinkInfo>`).
- Expected: one representation of the allowlist, typed status items, one query per gesture.
- Actual: adding a scheme leaves a stale message; reordering `items()` changes the painter's meaning;
  the owned return is fine (a borrow cannot outlive the local cache) but the double call in
  `handle_mouse` is avoidable. None of this is a defect today.
- Fix: derive the message from `ALLOWED_LINK_SCHEMES`; consider a `StatusItem` enum; resolve the link once
  in `handle_mouse` and pass it to `link_click`.

### F-TR-012 - Docs and report omit the findings above; one `link_at` doc sentence is imprecise

- Severity: nit - Confidence: high
- Evidence: `.swarm/units/KU-win-029/build/report.md:140-154` (limitations: always-on status, cursor
  recompute, half-open widget edge, relative URLs, char budget, Windows-only) vs F-TR-001/002/003/006/007/008
  (not mentioned); `state.rs:471-483` ("an offset outside every block resolves nothing") vs
  `summary.rs:103-120` and `state.rs:868-872` (`block_containing` clamps to the nearest block).
- Expected: the report's limitations match what a reviewer finds, and the doc describes the mechanism.
- Actual: the listed limitations are honest, but the status row's click-through, the stale post-save paint,
  the per-frame Latin-1 scan and the right-group overlap are undiscovered there; and an offset past the
  document is not "outside every block" - it resolves against the last block and then finds no link.
- Fix: add the first four items to the report's limitations/open questions and reword the `link_at`
  sentence ("an offset that no block contains still resolves against the nearest block, so it returns
  `None` unless a link span encloses it").

## Documented-limitation audit

- **Always-on status line**: honestly documented (`build/report.md:142-143`); it invalidated every viewport
  golden. A fair product question - `PaintPlan::status` is already an `Option`, so a config toggle is cheap
  if wanted.
- **Hand cursor recompute**: documented, and F-TR-004 now measures it; the cache is justified.
- **Half-open image edge**: documented and consistent with caret semantics; clicking a widget's right edge
  places the caret. Acceptable.
- **Relative destinations refused**: matches the brief's non-goal; the message explains it.
- **Char-based path elision**: documented; F-TR-007 is the missing right-side half of the same concern.
- **Windows-only behavior**: explicit in the report (`build/report.md:134-138`); nothing here can be
  observed on this host.
- **Not documented anywhere**: the status-row click-through (F-TR-001), the missing post-save repaint
  (F-TR-002), the email misclassification (F-TR-003), the Latin-1 per-frame scan (F-TR-006), the
  right-group overlap (F-TR-007) and the tiny-client overlap (F-TR-008).

## Strengths

- **The query is in the right layer.** `link_at` is a document query on `EditorState`, next to the other
  source-offset queries; the shell owns the gesture and the policy. `link_url` is a free function in
  kern-view so kern-core (out of scope) stays untouched.
- **The owned return is the right call.** The parse lives in a local one-entry cache, so a reference could
  only be had with interior mutability or retained state; `Option<LinkInfo>` is simple and correct. The
  plan's `&LinkInfo` was not achievable without that trade-off.
- **The scheme parser is careful.** ASCII-only schemes, a `/`, `?` or `#` before the colon rejects a URL as
  scheme-less, whitespace is trimmed, the allowlist is case-insensitive, and only plain Ctrl is the
  gesture (AltGr excluded). `javascript:`, `data:`, `file:`, `ftp:`, obfuscated `java\tscript:` and
  `\0https` all fail closed.
- **Definition freshness is handled properly across edits.** The retained map is used while valid, rebased
  on edits, and the index's rebuilt map is the fallback; the seeded test's per-block oracle exercises it.
- **The viewport refactor is a real improvement.** `FindBar::editor_height` is gone; `client_height` plus
  `editor_viewport_height()` is the single source for the find strip, the status row, the sheet geometry,
  the scrollbar page and hit testing, and every path (resize, find open/close/toggle, metrics, DPI, open)
  re-applies it.
- **Status content is derived, never stored.** `StatusInfo` is computed from the live app, so it cannot
  disagree with the editor (the paint staleness of F-TR-002 is the only gap).
- **The paint plan owns the geometry.** `StatusPaint` carries the rect and items, so the strip is assertable
  on Linux and the GDI backend only fills and prints - the same separation the settings sheet has.
- **Test breadth is good for the size**: 7 kern-view link tests, 11 shell link tests, 9 status tests
  (including the seeded replay with independent position/selection/link oracles), and the golden updated
  to render the status row.
- **The report is honest about the split** - headless vs type-checked - and the gate table reproduces
  exactly (897/0/4, clippy on both targets, fmt, gnu check, release build).

## Verdict

**APPROVE WITH CHANGES.**

All five ACs are met (AC-3's save update is correct in content but only reaches the screen after
F-TR-002's repaint), the design is sound and the test suite is strong where it looks. Before the unit is
called done:

- fix F-TR-001 (the status row must not edit the document or steal find focus);
- fix F-TR-002 (repaint after a successful save).

F-TR-003 through F-TR-012 are follow-ups/cleanup; F-TR-004 and F-TR-006 are the two worth scheduling soon
(the first because the cursor runs it per mouse move, the second because it runs per frame).
