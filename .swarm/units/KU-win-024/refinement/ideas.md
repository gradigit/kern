# KU-win-024 refinement ideas - after packaging basics

Advisory brainstorm for the unit after packaging. Nothing here is committed scope. Tags:
**Recommend** (do this), **Option** (viable, decide later), **Reject** (do not do this),
**Open** (needs evidence or a product decision).

What landed in KU-win-024: `windows/AppManifest.xml` (PerMonitorV2 + `true/pm`, longPathAware,
Common Controls v6, supportedOS, versioned identity), a generated multi-size `windows/assets/kern.ico`,
`windows/kern.rc` (icon, `VERSIONINFO`, manifest resource 1/24), a hand-rolled resource-embedding
`build.rs` that warns instead of failing without `rc.exe`/`windres`, a portable-zip
`windows/scripts/package-windows.ps1` with SHA-256, and the CI artifact step. Still absent:
`WNDCLASSW.hIcon`, installer/signing/WinGet, auto-update, associations, `windows/README.md`,
a shell benchmark packet, a release workflow, and any run on real Windows.

---

## 0. What must not regress

1. **Packaging never breaks a host build.** `cargo build --release` on Linux and
   `cargo check --target x86_64-pc-windows-gnu` stay green; a missing resource compiler is a
   `cargo:warning`, never an error (`build.rs`, `build_support/resource.rs`).
2. **Manifest identity.** PerMonitorV2 + `true/pm` fallback, longPathAware, Common Controls v6,
   and `assemblyIdentity` version == workspace version (tests/packaging.rs enforces it).
3. **Icon is a valid, regenerable container.** ICONDIR, contiguous entries, PNG chunks/CRC,
   IHDR == directory size, and 16/32/48/256 present. `gen-icon.py --check` must stay the oracle.
4. **The artifact contract.** `windows/target/package/Kern-<version>-windows-x64.zip` +
   `.sha256`, staged with exe, LICENSE, README, USAGE; CI uploads exactly that path.
5. **No packaging dependencies.** stdlib Python for the icon, hand-rolled `.rc` embedding; do not
   turn a missing tool into a cargo dependency without a policy decision.
6. **`kern-view` stays `#![forbid(unsafe_code)]`**, and the paint plan stays renderer-neutral: no
   `windows-sys` types may leak into `app.rs`/`paint.rs`/`kern-view`.
7. Both targets stay clippy `-D warnings` clean and formatted.

---

## 1. Packaging completion

| Item | Impact | Effort | Risk | Depends on | Call |
|---|---|---|---|---|---|
| Window icon (`hIcon` + `WM_SETICON` + AppUserModelID) (1.1) | High visibility | S | S | - | **Recommend now** |
| Binary/product naming (`Kern.exe`) (1.2) | Med | S | S | associations/installer | **Recommend decide now** |
| Icon quality: real 48px, 20/24/40, filter (1.3) | Med | S | S | - | **Recommend** |
| CI resource verification (fail if exe has no version/icon) (1.4) | High (silent failure) | S | S | windows-latest | **Recommend with bring-up** |
| CRT deployment (`+crt-static` or VC redist) (1.5) | High (clean VM) | S | S | bring-up | **Recommend verify, then decide** |
| Minimum OS honesty in the manifest (1.6) | Med | S | S | - | **Recommend** |
| `windows/README.md` + third-party notices (1.7) | Med | S | S | - | **Recommend** |
| `--version`/`--help` CLI (1.8) | Low-Med | S | S | - | **Recommend** |
| WinGet manifest (1.9) | Med | S-M | M | first GitHub release | **Option after v1** |
| Inno installer + associations (1.10) | Med | M | M | signing, naming | **Option v1.1** |
| Code signing posture (1.11) | Med (trust) | M | M | cert path | **Open / plan now** |
| Auto-update (1.12) | Low now | L | H | signing | **Reject for v1** |
| MSIX (1.13) | Low now | L | H | Store/signing | **Reject for v1** |
| Tag-driven release workflow (1.14) | Med | S-M | S | signing decision | **Recommend with v1 release** |
| Version generated from one source (1.15) | Low | S | S | - | **Option** |

### 1.1 Window icon: the exe has one, the window does not

`windows/crates/kern-shell/src/win32.rs` registers `WNDCLASSW { hIcon: ptr::null_mut(), .. }`, so
the title bar, Alt-Tab and taskbar show the generic icon even though `kern.rc` embeds
`IDI_KERN` (101).

- `LoadIconW(instance, 101 as *const u16)` (or `LoadImageW` with `LR_SHARED`) into `hIcon` at class
  registration; `WM_SETICON` with `ICON_SMALL`/`ICON_BIG` once the window exists (`WNDCLASSW` has
  no `hIconSm` member; the small icon is a `WM_SETICON`).
- Call `SetCurrentProcessExplicitAppUserModelID(L"Kern.Editor")` so taskbar grouping and a pinned
  shortcut do not depend on the exe path. This needs the `Win32_UI_Shell` feature.
- Only real Windows can judge it; add "title bar / Alt-Tab / taskbar / pinned" to bring-up.

### 1.2 Name the artifact what the product is called

The zip contains `kern-shell.exe`; `OriginalFilename` says `kern-shell.exe`; the product is Kern.
Users, associations and installers all bake this name in. Decide before v1 release:

- `[[bin]] name = "Kern"` (library stays `kern-shell`), update `kern.rc`, packaging tests,
  `package-windows.ps1`, CI paths and the smoke script; or
- keep the crate name but stage/rename to `Kern.exe` in the package script (less consistent).

The `--version` CLI (1.8) and the version resource should agree with the chosen name.

### 1.3 Icon quality

- The 48 px entry is nearest-neighbour scaled from 64 (report); implement a box/area-average
  downscale in `gen-icon.py` (still stdlib) or add a designed 48 px asset to the appiconset.
- Windows picks shell sizes by DPI: 20 px at 125%, 24 px at 150%, 40 px at 250%. Adding
  20/24/40 (and maybe 96) costs a few lines and removes blurry shell icons on scaled displays.
- PNG-compressed entries are fine on Windows 10/11. **Option:** emit classic DIB entries for
  <=48 px if Explorer shows artifacts in bring-up; do not do it speculatively.

### 1.4 CI must prove the exe actually got the resources

Right now a missing `rc.exe` only warns, so the uploaded artifact can silently lack icon,
manifest and version info. After the release build, assert on windows-latest:

- `(Get-Item target\release\kern-shell.exe).VersionInfo.ProductName -eq 'Kern'` and
  `FileVersion` matches the crate;
- `mt.exe -inputresource:"...\kern-shell.exe;#1" -out:extracted.manifest` and diff against
  `windows/AppManifest.xml` (or at least assert `PerMonitorV2`);
- `dumpbin /dependents` recorded in the log (see 1.5);
- fail the job if any of these are empty. This converts "resources are best effort" into
  "the release artifact always has them".

### 1.5 CRT deployment on a clean VM

Rust's MSVC target links the **dynamic** CRT by default (`vcruntime140.dll`). A fresh Windows VM
without Visual Studio or the VC++ redistributable cannot start the exe; `windows-latest` CI has
the redist installed and will never catch it. Options:

- `-C target-feature=+crt-static` for the release artifact (bigger exe, no dependency) -
  **Recommend** unless the size matters, or
- ship the VC++ redistributable / document it as a prerequisite, or
- build the artifact with the GNU toolchain (MinGW runtime links statically).

Verify on a clean VM first; then put the decision in `windows/Cargo.toml`/`.cargo/config.toml`
or the package script and in USAGE.md.

### 1.6 Minimum OS honesty

`AppManifest.xml` declares supportedOS for Windows 7, 8 and 8.1, but `win32.rs` statically imports
`SetProcessDpiAwarenessContext` and `GetDpiForWindow` (Windows 10 1607+) and uses PerMonitorV2
(1703+). The exe cannot even load on Windows 7/8.1, so those GUIDs are a false compatibility
claim. **Recommend** declaring only the Windows 10/11 GUID and writing the real floor
("Windows 10 1703+; validated on 10 22H2 and 11") in USAGE/README. Also consider adding explicit
`<trustInfo><requestedExecutionLevel level="asInvoker" uiAccess="false"/>` for clarity.

### 1.7 Docs and notices in the package

- `windows/README.md` still does not exist. It should cover build, run, test, smoke, bench,
  package, the resource-compiler gating and the unsigned caveat. Stage it in the zip instead of
  the macOS-focused root README (or stage both).
- Apache-2.0 distribution should carry third-party notices. Generate
  `THIRD_PARTY_LICENSES.md` (`cargo-about`/`cargo-license` or a checked-in list) and include it.
- Update USAGE.md after the first Windows session (it currently says "not validated").

### 1.8 A tiny CLI

`kern-shell.exe --version` / `--help` (print and exit 0) gives support a way to identify the
build, lets the packaging verifier assert the version without parsing the PE, and lets the
benchmark manifest record it. Must not be treated as a file path.

### 1.9 WinGet: the cheapest "install"

A portable-type WinGet manifest pointing at the GitHub release zip + SHA-256 gives
`winget install Kern` and `winget upgrade` with no installer and no admin rights. It is the right
first distribution step after the first tagged release; it does not need code signing (though
SmartScreen still warns). Keep the zip layout stable for it.

### 1.10 Inno Setup: only when associations/start menu matter

Inno (or WiX) is warranted when `.md` associations, Start-menu shortcuts, uninstall and
"Open with Kern" ship. Windows 10+ still routes the default-app choice through Settings
(UserChoice), so associations are a convenience, not a guarantee. Register under HKCU when
possible (no admin), with a ProgID (`Kern.Markdown`), the icon from the exe, `%1` and
`FriendlyAppName`. Defer until after v1; the portable zip + `Open with` covers v1.

### 1.11 Signing posture

Unsigned is honest today (SmartScreen warns). Decide the path now because it gates trust,
auto-update and installers:

- **Option:** SignPath Foundation (free for OSS, application required) - lowest cost.
- **Option:** Azure Trusted Signing (~$10/month; identity validation) - cheapest paid.
- **Option:** EV certificate + hardware token/HSM - most expensive, best reputation.
- **Recommend:** add an opt-in `-Sign` parameter to `package-windows.ps1` that runs `signtool`
  with a certificate from the store/env, timestamps, then re-hashes; plus a
  `Get-AuthenticodeSignature` report step in CI. No secrets in the repo. Do not block v1 on it,
  but write the decision in the release checklist.

### 1.12 Auto-update: reject for v1

A portable zip cannot self-update safely without signing (you would execute whatever the
network served). `winget upgrade` is the zero-code path. If a custom updater ever exists: fetch a
signed manifest, verify SHA-256 **and** Authenticode, then swap on exit (the exe is locked while
running) with a rollback copy. MSIX would give this for free but requires signing and a Store or
sideload story.

### 1.13 MSIX: reject for v1

Clean install/update and app identity, but requires signing (Store or a trusted cert), changes
file-association behavior, and adds packaging complexity for a 0-user product. Revisit only if
the Microsoft Store becomes a distribution goal.

### 1.14 Release workflow

There is no tag-driven release: the Windows workflow uploads an artifact per run only. Add a
`release.yml` on `v*` tags: build on windows-latest, package, optionally sign, create a GitHub
Release with the zip + sha256 + README/USAGE, then hand the URL/hash to a WinGet PR. Keep the PR
workflow as the CI gate.

### 1.15 One version source

`kern.rc`, `AppManifest.xml` and the crate version are hand-synced and guarded by tests. That is
acceptable, but a version bump touches three files. **Option:** have `build.rs` emit the `.rc`
(and manifest) into `OUT_DIR` with the version substituted, keeping the checked-in files as
templates. Do not have `build.rs` rewrite tracked files.

---

## 2. Renderer: R1 (GDI polish) / R2 (DirectWrite + Direct2D)

### 2.1 Where the renderer is today (M0)

`windows/crates/kern-shell/src/gdi.rs` is the whole renderer: one Consolas family at
16 px scaled by DPI, regular/bold/italic `HFONT`s, per-char `TextMetrics` (ASCII = cached cell
width, everything else = `GetTextExtentPoint32W` on the regular-font DC), and a `GdiPainter` that
fills backgrounds, runs, hits, selection, composition and caret with `TextOutW`. The paint plan
(`paint.rs`) is renderer-neutral and already carries `baseline`, per-run `width` and style bits.
`paint_frame` in `win32.rs` creates a memory DC + bitmap on **every** `WM_PAINT`.

### 2.2 What is actually wrong, ranked

| Item | Evidence | Impact | Fix in |
|---|---|---|---|
| Metrics/painter font mismatch | `GdiMetrics` always measures the regular font; the painter draws strong/emphasis with bold/italic | Low now (monospace), real later | R1 |
| No font fallback | Consolas has no CJK/emoji; measurement and drawing can disagree once GDI font-links at draw time | High for CJK users | R1 probe / R2 |
| Per-char non-ASCII GDI call | `advance` calls `GetTextExtentPoint32W` per non-ASCII char; layout and paint repeat it | Med (CJK docs) | R1 |
| Baseline ignored in paint | plan has `baseline`; painter draws `TextOutW` at line top | Low with one font, wrong with fallback | R1 |
| Back buffer recreated per paint | `paint_frame`: `CreateCompatibleDC`/`CreateCompatibleBitmap` every frame | Med | R1 |
| Brushes recreated per paint (caret per line!) | `GdiPainter::paint` | Med | R1 |
| No clipping | runs/hits/caret can overdraw the find strip or right edge | Low-Med | R1 |
| No plan chrome | only text/selection/hits/caret/composition/strip are drawn; code backgrounds, quote bars, table rules, list bullets, task boxes are plan-invisible | Med (WYSIWYG feel) | R1 (plan + painter) |
| No shaping/kerning/ligatures | `TextMetrics::advance(char)` is context-free by design | Med for proportional text, high for CJK clusters | R2 |
| No pixel or plan goldens | tests assert structure only | High (regressions invisible) | R1 harness |

### 2.3 R1: one GDI-polish unit (all Linux-testable except judgment)

1. **Advance cache:** a `CachingMetrics<M>` wrapper in `kern-layout` (interior mutability like
   `CountingMetrics`) or a per-font `HashMap<char, f32>` inside `GdiMetrics`. Test on Linux with
   `CountingMetrics`: a second layout pass measures zero chars. This is the cheapest real win.
2. **Measure with the font that draws:** either commit to monospace (bold/italic advances equal)
   and document it, or add the style/font variant to the measurement seam later. At minimum add
   a Windows probe asserting regular vs bold vs italic advances for the corpus.
3. **Fallback probe before fallback code:** on Windows, compare `GetTextExtentPoint32W` for
   CJK/emoji against the actual drawn extent (`GetBoundsRect`/`GetGlyphOutline` or a DIB
   round-trip). If they differ, fallback is a correctness bug, not a cosmetic one.
4. **Baseline-correct draw:** `y + baseline - ascent` (or draw through `ExtTextOutW` with an
   explicit baseline conversion), so fallback fonts with different ascents still sit on the
   line's baseline.
5. **Persistent back buffer + brushes:** allocate on size change, keep `HDC`/bitmap/brushes in
   `Host`, delete on `WM_DESTROY`; one caret brush, one per theme color.
6. **Clip:** `IntersectClipRect` to the editor viewport and the strip before painting each.
7. **Chrome as plan data:** add code-span background, quote bar, table rules, list bullets and
   task boxes to `PaintPlan` (headless-tested), then paint them in GDI. Keep it minimal: only
   what the display map already knows.
8. **`MulDiv` for DPI:** replace `FONT_HEIGHT * dpi / 96` truncation; check `GetTextMetricsW`
   failure (line height 0 = invisible editor).

### 2.4 R2: DirectWrite + Direct2D

The stack decision (`wiki/windows-rewrite.md`) is DWrite shaping + D2D/DXGI rendering. Do not start
it before a Windows session judges R1; the GDI M0 is good enough to find real bugs and R2 before
that risks fixing the wrong ones. Split it:

- **(a) Shaping seam in layout:** extend `TextMetrics` with a run-level method (see 2.7) and
  implement it with DWrite (`IDWriteTextAnalyzer`/`IDWriteTextLayout`): itemization, fallback,
  cluster advances, combining marks, bidi.
- **(b) DWrite painter:** `IDWriteBitmapRenderTarget` over the existing HDC is the smallest
  real-text drawing step (no D2D yet); then
- **(c) D2D/DXGI:** swap chain, glyph atlas, dirty rects - only when the performance claim is
  measured and GDI is the bottleneck.

### 2.5 The smallest real-text step

**Recommend:** implement a DWrite-backed `TextMetrics` + a per-run DWrite paint into the existing
HDC (`IDWriteBitmapRenderTarget`), keeping the plan and layout unchanged. Rationale:

- It fixes shaping, fallback and cluster widths in one move, without a D2D/DXGI rewrite or a
  plan redesign.
- `TextRun.x/width` are explicit in the plan, so each run can be drawn as its own DWrite layout at
  `run.x`; small width disagreements between layout and shaping cannot accumulate.
- The layout still wraps on `TextMetrics::advance`, so per-char widths must still be plausible;
  a DWrite fallback-aware `advance(char)` (cached) is enough until the run-level seam (2.7).
- Dependency decision: check whether `windows-sys 0.101` exposes the needed `IDWrite*` COM
  interfaces; if not, this is the moment to decide between raw vtables and adding the `windows`
  crate alongside `windows-sys`.

Sequence: R1 items 1/4/5/6 -> golden harness (2.6) -> width differential (GDI vs DWrite) ->
DWrite measure/draw probe -> judge on Windows -> D2D only if it earns it.

### 2.6 Golden testing: Linux vs Windows

| Level | Where it runs | What it asserts | Why there |
|---|---|---|---|
| 1. Paint-plan goldens | Linux, every PR | Exact `PaintPlan` structure for a fixture corpus (styles, wrap widths, selection, hits, composition, find strip) | The plan is renderer-neutral and deterministic under `MockMetrics`; pixel output is not testable here |
| 2. Metrics-fixture replay | Linux, every PR | Layout/plan goldens using real Windows font advances captured once | GDI/DWrite do not exist on Linux, but their numbers can be replayed as data |
| 3. Offscreen pixel goldens | Windows CI/box, opt-in | Rendered DIB pixels vs checked-in images with tolerance | Only Windows has GDI/DWrite (Wine is a different rasterizer, not an oracle) |
| 4. Manual screenshots | Windows box | DPI 100/150/200, multi-monitor, IME, real font rendering | The judgment calls a human must make |

Concrete shapes:

- **Plan goldens:** serialize `PaintPlan` deterministically (JSON via a dev-dependency
  `serde_json`, or a compact line format), `KERN_BLESS=1` to regenerate, fixtures under
  `windows/crates/kern-shell/tests/golden/`. Reuse the existing `test-fixtures/native-editor-golden`
  documents and a few synthetic ones (find strip open, composition live, selection, 3.8 MB
  fixture first viewport). Assert on every PR.
- **Metrics fixture:** a Windows-only probe binary dumps `(codepoint, advance)` for a corpus
  (ASCII, Latin-1, CJK, astral emoji, combining marks) plus font identity (path, version,
  SHA-256) and `line_height/ascent` at 96 DPI to a checked-in TSV/JSON. A `FixtureMetrics`
  replays it on Linux. Regeneration is an explicit command and a reviewed diff, never
  auto-blessed - a change means the Windows font changed.
- **Pixel goldens:** no window needed - create a 32-bit DIB section + memory DC, paint fixed
  plans with a bundled OFL test font (not Consolas, whose version varies by Windows build), fixed
  96 DPI, `ANTIALIASED_QUALITY` (ClearType depends on system settings), then compare with
  tolerance (max channel delta <= 8, mean <= 1, or a small SSIM threshold). Store BMP (trivial,
  no codec) or add a `png` dev-dependency for reviewable images. On failure write the actual
  image as a CI artifact. Skip, do not fail, off Windows.
- **Width differential (Windows):** for every run, assert `|plan width - DWrite shaped width|`
  is below a fraction of a pixel per char over a corpus. Catches fallback/kerning mismatches
  without pixels.
- **Do not** run pixel goldens on Linux or under Wine: GDI/DWrite are absent, Wine's rasterizer
  differs, and font files differ - a passing test would be meaningless.

### 2.7 The metrics seam cannot shape

`TextMetrics::advance(char)` is context-free: no string, no neighboring chars, no style. That is
why the trait docs already ask a shaping backend to "return the cluster advance on the last char
and zero on the rest" - a workaround. Kerning, ligatures and bidi cannot be expressed at all.

**Recommend** extending the trait additively:

```rust
fn advance_run(&self, text: &str) -> Vec<f32> {
    text.chars().map(|ch| self.advance(ch)).collect()
}
```

Every mock/existing implementation keeps working through the default; layout consumes runs when
it has them; a DWrite implementation shapes the run and distributes cluster advances. Do this
before R2(a), with a Linux test that `advance_run` is exactly the sum of `advance` for the
default and with a synthetic shaping metrics that proves cluster distribution is respected by
wrapping and hit testing.

---

## 3. Windows benchmark harness and artifact packet

### 3.1 Current state

`kern-bench` is claim-safe for the **portable core** (12 metrics: rope, parse, inline/cache,
decoration, display map, incremental reparse, edit), with fixture SHA-256, environment record,
percentiles, JSON baselines, a variance gate and regression detection. There is **no shell
benchmark**, no latency log, no `windows/benchmarks/` packet and no Windows README.

### 3.2 Shell benchmark rows

Add a `shell` workload to `kern-bench` (it can depend on `kern-shell`; the Windows deps are
target-gated, so the harness still builds on Linux) rather than a second harness with a second
schema:

| Row | What it measures | Where |
|---|---|---|
| `app_open_ms` | read + decode + `App::new` + first layout of the 3.8 MB fixture | both |
| `first_layout_ms` | full layout build (compare with the ~230 ms wiki number) | both |
| `keystroke_to_plan_ms` | mixed edits -> layout sync -> `paint_plan` (p50/p95), the money metric | both |
| `paint_plan_ms` | plan build with find strip open / scrolled / long lines | both |
| `set_metrics_ms` | DPI change re-measure (023's 2.2 cost) | both |
| `find_query_ms` / `replace_all_ms` | 021/022 paths on the fixture | both |
| `composition_paint_ms` | long CJK composition overlay | both |
| `gdi_paint_ms` | offscreen DIB paint of a full viewport frame | Windows only |
| `dwrite_paint_ms` | same plan through DWrite (after R2 probe) | Windows only |

Also add a `--latency <csv>` mode that turns a latency log into p50/p95/p99, so the packet has one summarizer.

### 3.3 Latency log in the host

`KERN_LATENCY_LOG=<path>` (off by default): one CSV row per input-driven paint,
`total_us,paint_us,msg,lines,bytes,dpi,composition` from input dispatch to the end of the blit.
Implementation notes: `Instant`/`QueryPerformanceCounter`, a `BufWriter` in `Host`, flush on
`WM_DESTROY`; do not allocate per frame; never measure in debug builds for claims. This is the only
number that includes the GDI present and the message loop.

### 3.4 Artifact packet

`windows/scripts/bench-windows.ps1` writes
`windows/benchmarks/<UTC timestamp>-<host>/`:

```
MANIFEST.md        commit, dirty, branch, fixture SHA, exe version/SHA, zip SHA,
                   OS build, CPU, RAM, GPU, DPI, refresh, power plan, VM/battery,
                   rustc/cargo, exact commands, pass/fail of the variance gate
environment.json   the machine-readable form of the above
core.json          kern-bench --json --save-baseline
shell.json         shell rows (same schema)
latency.csv        optional KERN_LATENCY_LOG capture
console.log        raw stdout/stderr
```

Ad-hoc packets can be gitignored; any packet that backs a published claim must be committed or
attached to the release, because a number without its packet is not a claim.

### 3.5 Claim-safety rules

1. **One machine, one session, one OS build, one DPI, one power plan** per comparison. Never
   compare a baseline captured elsewhere; the harness records provenance but does not enforce it.
2. Pin **commit + dirty flag + fixture SHA-256 + release profile + rustc + CPU + power plan**.
3. **N >= 50** measured runs (warmup >= 5) for published percentiles; report p50/p95/p99 and the
   CV; a failed variance gate invalidates the run.
4. Publish the **raw JSON/CSV**, not a hand-typed table. The packet is the claim.
5. **"Fastest"** requires a same-machine head-to-head against named competitors, with their
   versions, settings and the same fixture in the packet. Otherwise say "fast on this machine".
6. State **cold vs warm cache**; never mix them in one number.
7. No benchmarks from debug builds, under a debugger, on battery/VM for claims (mark VM runs).
8. No CI perf gating on shared runners - CI only smoke-tests the harness plumbing.

### 3.6 Harness maintenance

The known flaky `kern-bench cli_contract::json_combines_with_save_and_compare_baseline` should be
fixed with a huge `--threshold` (per `.swarm/program.md`) in a small harness-maintenance change,
not permanently excluded. Also consider a report `schema_version` so old baselines fail loudly.

---

## 4. First Windows bring-up checklist

Run the **release artifact** (the debug exe opens a console by design). Record every row as
PASS/FAIL + screenshot/log in the unit report. Use a clean VM/user for install checks and real
hardware for perf.

**Expected to fail or be missing today (do not file as regressions):** window/taskbar icon
(hIcon null), drag-and-drop (no `WM_DROPFILES`/`DragAcceptFiles`), CJK find-field typing,
IME double-insert, per-clause IME display, `WM_GETMINMAXINFO` minimum size, external-change watch,
crash recovery/autosave, dark mode, menu bar, image/math rendering. Everything else failing is a
real bug.

### 4.1 Preflight

- [ ] Windows 10 22H2 and Windows 11 VMs/boxes; non-admin user; 100% and 150% monitors.
- [ ] Japanese, Korean, Chinese (Pinyin) and (if possible) Vietnamese IMEs installed.
- [ ] Download the CI artifact, verify `SHA-256`, unzip to a path with spaces and non-ASCII
      (`C:\Users\名前\Desktop\Kern 0.1`), and to a read-only-ish path (`C:\Program Files\Kern`).
- [ ] No Visual Studio / VC++ redist installed on the clean VM (CRT check, 1.5).
- [ ] SmartScreen: note the warning and the "Run anyway" path; `Unblock-File` behavior.

### 4.2 Launch and window

- [ ] No argument -> open dialog; cancel -> empty editor; open a fixture.
- [ ] Fixture path with spaces/unicode; relative path; >260-char path; nonexistent path;
      directory path; second instance with another file.
- [ ] Title `stress-test.md - Kern`; resize/maximize/minimize/restore; tiny window; wheel and
      scrollbar; Alt+Tab/taskbar/title-bar icon; pinned shortcut icon.
- [ ] Close via X, Alt+F4, taskbar, and (dirty) save/discard/cancel; log off/shutdown prompt.

### 4.3 Editing

- [ ] ASCII, CJK via IME, astral emoji (surrogate pair), combining marks, dead keys and AltGr
      (German/French layout), Enter/Backspace/Delete/Tab.
- [ ] Undo/redo, select all, click/drag/shift/double/triple, drag autoscroll, wheel during drag.
- [ ] Copy/cut/paste against Notepad; paste CRLF and large text; clipboard with only non-text.
- [ ] Focus loss/regain: caret blink, clipboard, composition policy.

### 4.4 IME matrix (per installed IME)

- [ ] Start/update/commit/cancel; exactly one insert (double-insert guard, 023 §1.1).
- [ ] Esc, Enter, Backspace, arrows inside composition; composition over a selection; at a wrap
      boundary; while scrolled; focus loss.
- [ ] Candidate window position; composition window (if the app draws its own underline, mask
      `ISC_SHOWUICOMPOSITIONWINDOW`).
- [ ] Type a CJK query into find/replace (known broken, 023 §1.5).

### 4.5 DPI

- [ ] 100/150/200% scale; cross-monitor drags with a long wrapped document, find strip open,
      selection, live composition, scrollbar mid-document; caret/hit-test/strip/IME window after
      each move.
- [ ] Font, line height and caret size after `WM_DPICHANGED`; no double re-layout stall.

### 4.6 Find/replace and files

- [ ] Ctrl+F/H, Tab between fields, Enter, Alt+R/Alt+A, truncation refusal, one undo, resize with
      one and two rows at 100/150%.
- [ ] UTF-8/BOM, UTF-16 LE/BE, Latin-1, CRLF/CR/LF round-trip; save-as; read-only file; locked
      file; disk-full-ish failure; dirty title; close prompt.

### 4.7 Packaging verification

- [ ] `mt.exe -inputresource:"kern-shell.exe;#1" -out:manifest.xml` matches `AppManifest.xml`.
- [ ] Explorer Properties -> Details shows ProductName Kern and the version.
- [ ] Icon in Explorer, title bar, Alt-Tab and taskbar (after 1.1).
- [ ] `Get-AuthenticodeSignature` reports NotSigned (expected); zip contents and hash match the
      published `.sha256`.
- [ ] `dumpbin /dependents` shows (or does not show) `VCRUNTIME140.dll` - decide 1.5 from it.

### 4.8 Scripts

- [ ] `smoke-windows.ps1` on the dev box. It currently waits 3 s; improve it to wait for
      `MainWindowHandle != 0`, assert the title, close, expect exit 0 (023 §3.4). Add an opt-in
      `-UiSmoke` (AppActivate + SendKeys + clipboard round-trip + Ctrl+S + clean title) and a
      `-Matrix` checklist mode.
- [ ] `package-windows.ps1` (and the future `bench-windows.ps1`) end-to-end; artifact uploaded.

---

## 5. What remains for a usable v1

Definition to aim at: **a trustworthy daily editor** - open, type in your language, find/replace,
save without losing work, on any Windows DPI, with a dark mode and a discoverable menu.

| Feature | State after 024 | v1 call | Why |
|---|---|---|---|
| Open/save/close + encodings | Implemented, unrun on Windows | **v1**, validate in bring-up | Core contract |
| Find/replace | Implemented, unrun | **v1**, validate | Daily use |
| IME | Composition model exists; double-insert unguarded; find fields cancel IME | **v1 blocker** (023 §1.1, §1.5) | Typing CJK is table stakes |
| DPI | Manifest now embedded; no minmax; multi-monitor unproven | **v1 blocker** (validate) | Wrong scale = unusable |
| Data safety | No external-change watch, no autosave/crash recovery | **v1 blocker** | An editor that loses work is not usable |
| Menu/status bar | None | **Near v1** | Discoverability of Open/Save/Find/Undo |
| Dark mode + theme | Fixed light `Theme` | **Near v1, cheap** | Expected on Windows |
| Settings | Nothing persists (not even window placement) | **Minimal v1**: `%APPDATA%\Kern\config.toml` (theme, font size, recent/window) once dark mode exists; dialog post-v1 |
| Find strip as child `EDIT` | Painted rows, no IME | **Near v1** (or 023 §1.5 A) | CJK find |
| Window/taskbar icon | Missing | **v1 polish** (1.1) | First impression |
| Drag-and-drop | Missing | **Near v1** | Expected Windows behavior |
| Recent files / jump list | Missing | Post-v1 | Convenience |
| Tabs / split | Missing | Post-v1 | Not needed for v1 |
| Outline panel | Missing | Post-v1 | Needs panel + heading model |
| Images | Widget placeholder only | Post-v1 rendering; **decide the placeholder policy now** (alt text, not a silent box) | WIC decode is a unit |
| Math | No engine | Post-v1 (paint source/placeholder) | Separate project |
| Mermaid | Needs JS runtime | **Reject for v1** | Contradicts no-WebView identity |
| TSF | IMM32 only | Post-v1 unless bring-up shows IMM32 is insufficient | 023 §1.7 |
| DWrite/D2D | GDI M0 | R1 for v1 if possible; R2 post-v1 unless perf/quality forces it | Stack decision |
| Installer/signing/WinGet/auto-update/associations | Portable zip only | Post-v1 (WinGet first) | Distribution, not editing |
| Accessibility (UIA) | None | **Open** - a native text surface with no UIA is a real v1 gap if accessibility is in scope | Product decision |

---

## 6. Next units ranked

Scores 1-5: impact = product value, effort = cost (5 = most), risk = chance of subtle bugs or
rework. Ratio = impact / (effort + risk). Ties by impact.

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **Dark theme + minimal settings + window icon** | 3 | 2 | 1 | 1.00 | Cheapest visible polish; folds 1.1/1.3 in |
| 2 | **Bring-up validation** | 5 | 3 | 3 | 0.83 | Highest impact; needs a Windows box/VM |
| 3 | **IME/DPI host hardening** (023 §1.1, §1.5, §2.2, §2.3, §2.6) | 4 | 2.5 | 2.5 | 0.80 | v1 blockers; mostly headless |
| 4 | **Renderer R1 + plan/metrics goldens** | 4 | 3 | 2 | 0.80 | Correctness + perf + test harness |
| 5 | **Data safety** (external change watch, autosave, crash recovery) | 4 | 3 | 2 | 0.80 | v1 blocker; mostly headless |
| 6 | **Benchmark harness + artifact packet + flaky fix** | 3 | 3 | 1 | 0.75 | Backs every claim |
| 7 | **Menu bar + status bar** | 3 | 3 | 1 | 0.75 | Discoverability |
| 8 | **Child `EDIT` find strip** | 3 | 2 | 3 | 0.60 | Focus routing; validate on Windows |
| 9 | **Installer/signing/WinGet/release workflow** | 3 | 3 | 2 | 0.60 | Distribution; needs a signing decision |
| 10 | **Outline panel** | 3 | 4 | 2 | 0.50 | Post-v1 |
| 11 | **DWrite/D2D renderer R2** | 4 | 5 | 4 | 0.44 | Do after a Windows judgment of R1 |
| 12 | **Images (WIC decode/paint)** | 2 | 3 | 2 | 0.40 | Placeholder policy now, rendering later |
| 13 | **Math rendering** | 2 | 4 | 3 | 0.29 | Separate project |
| 14 | **Mermaid** | 2 | 5 | 3 | 0.25 | Reject for v1 |

### Recommended next 2

1. **Bring-up validation** the moment a Windows box or VM exists. Every other choice (R1 vs R2,
   IME policy, v1 scope) is a guess until the app runs; 023 and 024 added more unrun host code
   (IME, DPI, resources, packaging). The output is a bug list with screenshots, not a green check.
2. **IME/DPI host hardening** as the unit that can run in parallel without Windows: the
   double-insert guard, CJK composition in the find fields, DPI re-layout coalescing,
   `WM_IME_SETCONTEXT`/`WM_IME_REQUEST`, `WM_GETMINMAXINFO`. It is the part of bring-up that can
   be fixed before bring-up and it removes the two known landmines.

If a Windows screen is available for judging output, **Renderer R1 + goldens** is the strongest
third: it makes the CJK/IME findings meaningful and establishes the plan/metrics/pixel test
levels that every later renderer change depends on. The benchmark packet is fourth; dark mode is
the cheap polish to fold into any of them.

---

## 7. Open questions

1. Is there a Windows box/VM available this cycle, or is bring-up still blocked?
2. Is `Kern.exe` the intended binary name (1.2), and is the crate rename worth it now?
3. Signing: apply to SignPath Foundation, buy Azure Trusted Signing, or stay unsigned for v1?
4. Is `+crt-static` acceptable (exe size) or do we ship/document the VC++ redistributable?
5. Is the minimum OS Windows 10 1703, 1809, or 11 only (1.6)?
6. Which IMEs can actually be validated (Japanese MS-IME, Korean, Pinyin, Vietnamese)?
7. Do we bundle an OFL test font for pixel goldens, and is a `png` dev-dependency acceptable?
8. Does `windows-sys 0.101` expose the DWrite COM interfaces, or does the DWrite step require
   the `windows` crate?
9. Is dark mode required for v1, and is the menu bar required or are shortcuts enough?
10. Is accessibility (UIA) in v1 scope? A native text surface with no UIA is a real gap.
11. What is the first tagged release, and does WinGet follow it immediately?
