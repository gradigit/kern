# KU-win-045 build report

## Status

Complete: math renders as normalized Unicode text on Windows (inline and block),
with the raw source revealed on the caret's line and the document export
unchanged. All acceptance gates pass; the Windows evidence is a real MSVC
build, launch and PrintWindow capture in a separate build tree
(`C:\kern-build-045`) because the kern-bench packet was running in
`C:\kern-build` and was not disturbed.

## What changed

### `kern-core/src/math.rs` (new)

`normalize_latex(source: &str) -> String`, the portable LaTeX-to-Unicode
approximation (the Windows counterpart of macOS `MathTextRenderer`).

- **Contract**: never panics on any `&str`; unbalanced braces (escaped ones
  excluded) return the trimmed source unchanged; sources over
  `MAX_MATH_SOURCE` (4096 bytes) return a char-boundary prefix plus `…`;
  deterministic; idempotent on normal text.
- **Bounded work**: rendering can expand exponentially (`\frac{X}{X}`
  duplicates `X`), so one shared `Budget` (4 × the source cap) spans the whole
  recursion and a pathological formula returns a normalized prefix instead of
  hanging. Recursion is also depth-capped (64).
- **Bare groups keep their braces** (`{x}` → `{x}`): braces are structural
  only as arguments of a known command or scripts. This is what makes the
  output a fixed point of a second pass, including for unknown commands
  (`\unknown{x}` stays `\unknown{x}`).
- **Escaped braces are literal**: `\{x\}` → `{x}`, and a second pass keeps the
  braces (a bare group is literal), so the output is idempotent.

Mapping table (also in the module docs):

| LaTeX | Unicode | Notes |
|---|---|---|
| `\frac{a}{b}`, `\dfrac`, `\tfrac` | `a/b` | operands parenthesized when compound: `(a+b)/c` |
| `\sqrt{x}` | `√x` | `√(x+1)` when compound; `\sqrt[3]{x}` → `³√x` |
| `\alpha`..`\omega`, uppercase Greek | `α`..`ω`, `Γ`..`Ω` | full table, variants (`\varepsilon`, `\vartheta`, `\varphi`, …) |
| `\times \cdot \div \pm \mp` | `× ⋅ ÷ ± ∓` | binary operators |
| `\le \ge \ne \approx \equiv` | `≤ ≥ ≠ ≈ ≡` | relations |
| `\to \rightarrow \leftarrow \Rightarrow \iff` | `→ → ← ⇒ ⇔` | arrows |
| `\infty \sum \prod \int \oint` | `∞ ∑ ∏ ∫ ∮` | big operators keep their scripts |
| `\in \notin \subset \cup \cap` | `∈ ∉ ⊂ ∪ ∩` | sets |
| `\forall \exists \nabla \partial` | `∀ ∃ ∇ ∂` | misc |
| `x^2`, `x^{10}` | `x²`, `x¹⁰` | Unicode superscripts |
| `a_i`, `a_{ij}` | `aᵢ`, `aᵢⱼ` | Unicode subscripts |
| `x^{q+1}` (unmappable) | `x^(q+1)` | documented fallback `^(...)` / `_(...)` |
| `\text{...}`, `\operatorname{...}` | text as written | spaces kept |
| `\mathrm \mathbf \mathit \mathsf \mathtt` | group content | no font styling |
| `\mathbb{R}` / `\mathcal{L}` | `ℝ` / `ℒ` | letters without a Unicode form stay |
| `\begin{aligned}` / `\end{aligned}` | nothing | known environments are transparent; unknown ones stay verbatim |
| `\{ \} \$ \% \& \_ \#` | `{ } $ % & _ #` | escapes |
| `\,` `\;` `\:` `\quad` `\qquad` | one space | spacing; `\!` → nothing |
| `\\` | one space | the normalizer output is single-line |
| `\left` `\right` | nothing | the delimiter stays; `\left.` drops the dot |
| `\unknown` | `\unknown` | unknown commands stay verbatim |

### Math in the inline tree (`kern-core/src/inline.rs`, `parser.rs`, `cache.rs`)

- `GFM_OPTIONS` enables pulldown-cmark's `ENABLE_MATH` (a Kern extension). The
  parser still never rewrites the author's text: math events carry the source.
- New `InlineKind::Math` / `InlineKind::MathBlock` leaf frames from
  `Event::InlineMath` / `Event::DisplayMath`; the inner expression range is
  derived from the source (dollar runs stripped, escaped `\$` respected).
- `INLINE_PARSER_VERSION` bumped to 2 so cached parses from the old parser can
  never be reused.

### Decoration (`kern-core/src/decoration.rs`)

- New style bits `StyleSet::MATH` and `StyleSet::MATH_BLOCK`.
- Unrevealed math: `$` delimiters are `Hidden` markers, the expression is a
  `Text` piece with the math style. Display math additionally carries
  `MATH_BLOCK`.
- **Line-scoped reveal**: math shows its raw source while the caret is on any
  line of the formula (`Reveal::caret` → caret line, compared with the node's
  line interval). Revealed math is plain source text (no math style), the
  delimiters are `MARKER` text. The inline `decorate` primitive, which has no
  line context, keeps the node-scoped closed-interval rule.
- Export is unchanged: decoration is a read-only partition of the source.

### Display map (`kern-core/src/display.rs`)

- New `DisplayKind::Math { styles, text }`: the source range keeps its bytes,
  the display range is the normalized text's UTF-16 width. Entries are still
  split at `\n` so the line table stays exact.
- Mapping is atomic like a widget, but several units wide: a source offset
  inside maps to the entry's display start (`Before`) or end (`After`), and a
  display offset inside maps back to the source start/end. The hidden view is
  only ever shown while the caret is away from the formula, so the coarse
  mapping never fights the caret.
- `display_text()` emits the normalized text; `memory_stats()` counts it.

### Layout (`kern-layout/src/layout.rs`, `metrics.rs`)

- A `DisplayKind::Math` entry becomes exactly one `AtomKind::Math` atom whose
  advance is the shaped width of the normalized text in the math style. It is
  unbreakable (v1): a formula wider than the line overflows instead of being
  split (documented).
- `ShapeStyle::from_set` shapes math italic (TeX math variables).

### Shell (`kern-shell/src/paint.rs`, `theme.rs`, `gdi.rs`, `app.rs`, `outline.rs`)

- `Style::Math { display }`, mapped from the style bits (marker still wins).
- `Role::Math` + `Palette::math`, contrast-checked in all three built-in
  themes: light `#7b2d8e`, dark `#d9a6e0`, high contrast `#ff9fff`.
- GDI paints math with the italic font variant; the DirectWrite path shapes it
  from `ShapeStyle` (no backend-specific branch needed).
- `line_runs` paints the normalized text at the layout's measured advance.
- The outline includes math entries when locating heading content.

## Gates

All commands run in this checkout; `CARGO_TARGET_DIR` pointed at the unit's
scratch target because another session held the workspace target lock.

| Gate | Command | Result |
|---|---|---|
| AC-1 release build (Linux host) | `cd windows && cargo build --release` | pass |
| AC-2 GNU check | `cargo check --workspace --target x86_64-pc-windows-gnu` | pass |
| AC-3 tests | `cargo test --workspace --no-fail-fast` | pass: 1,313 tests, 0 failed, 2 ignored |
| AC-5 clippy host | `cargo clippy --workspace --all-targets -- -D warnings` | pass |
| AC-5 clippy GNU | `cargo clippy --workspace --target x86_64-pc-windows-gnu -- -D warnings` | pass |
| AC-5 fmt | `cargo fmt --check` | pass |
| AC-1/AC-4 Windows build | `C:\kern-build-045> cargo build --release -p kern-shell` (MSVC) | pass (19.7 s) |
| AC-4 Windows capture | launch `kern-shell.exe math-fixture.md`, PrintWindow | pass (see evidence) |
| Windows tests | `C:\kern-build-045> cargo test --workspace --no-fail-fast` | all targets pass except two pre-existing/environmental failures (below); kern-shell lib: 184 passed, 1 ignored |

Test counts (this change adds 18 math unit tests, 7 decoration tests, 2 display
tests, 3 layout tests and 1 paint test = 31):

- kern-core: 190 lib tests + 23 block decoration + 1 block differential + 8
  decoration + 1 fixture block index + 1 fixture line perf + 17 incremental
  blocks + 3 inline spans + 3 randomized buffer + 15 reference links + 2 spec
  conformance.
- kern-layout: 86 lib tests + 14 hit testing + 29 incremental + 12 insets + 26
  layout contract + 3 math layout + 5 metrics seam + 1 randomized + 14 shaping
  + 2 styled seam + 8 viewport contract + 7 widget size + 1 wrap equivalence.
- kern-view: 7 lib + 14 commands + 14 composition + 11 edit roundtrip + 12 find
  + 12 insets + 8 links + 10 metrics + 19 motion matrix + 3 randomized + 23
  replace + 5 reveal + 20 selection + 10 undo redo.
- kern-shell: 177 lib + 10 shell-bench + 6 app + 4 benchmarks packet + 12
  commands + 11 composition + 9 docs + 18 editing + 30 encoding + 20 file
  lifecycle + 18 find + 9 images + 7 ime + 9 insets + 2 latency + 20 links +
  18 new document + 23 outline + 21 overlay mouse + 32 packaging + 11 paint
  plan + 2 paint plan golden + 1 panic hook + 1 panic hook display + 25 quick
  open + 3 randomized + 22 replace + 8 repro + 24 settings + 23 settings sheet
  + 2 shaped + 5 shell bench + 10 status + 3 style seam.

Two Windows targets fail for reasons unrelated to this change (neither
touches math; the first is environmental and the second is a pre-existing
portability bug by inspection):

- `kern-shell --test packaging` `ci_checks_the_icon_and_uploads_the_package`:
  reads `.github/workflows/windows.yml`, which is outside the copied `windows/`
  tree (`C:\kern-build-045\.github` does not exist). Environmental: the build
  tree is a copy of `windows/`, not the whole repo.
- `kern-shell --test status` `path_and_dirty_follow_open_edit_and_save`:
  asserts a status path starts with `/`, i.e. a Unix absolute path; on Windows
  it starts with `C:\`. Pre-existing portability bug in the test, not in the
  editor.

The kern-bench `cli_contract::json_combines_with_save_and_compare_baseline`
test is timing-flaky under load (pre-existing, documented in
`.swarm/program.md`): it failed once and passed on both full re-runs. It is not
related to this change.

## Windows capture evidence

Build tree `C:\kern-build-045` (a copy of `windows/`; `C:\kern-build` was left
alone while the kern-bench packet ran there). MSVC release build, then:

1. `kern-shell.exe C:\kern-build-045\math-fixture.md` - window titled
   `math-fixture.md - Kern`, 900x700.
2. `capture.ps1` (copied into the evidence dir) - `PrintWindow(hwnd, hdc, 2)`
   into a `System.Drawing.Bitmap`, saved as PNG.
3. Same for `literal-fixture.md`, byte-identical text except every `$` is
   escaped `\$` - the control that paints raw source as ordinary text.

The host user's theme is High Contrast (black background, white text, math
`#ff9fff`). Analysis of the captures (`analyze_math_png.py`, in the evidence
dir):

| Capture | math-hue pixels | inline band ink / rightmost x | block band ink / rightmost x |
|---|---|---|---|
| `math.png` (`$...$` active) | 556, rows 57-72 and 120-136 | 1157 / 276 | 840 / 192 |
| `literal.png` (`\$...\$`) | 0 | 1847 / 400 | 1363 / 314 |

Reading: the math capture paints formula glyphs in the math role color
(none in the control), and the rendered formula is markedly narrower than the
raw source on the same lines (e.g. the inline line ends at x=276 instead of
x=400) - the pixels of `E = mc² ...` instead of `$E = mc^2$ ...`.

Evidence files: `.swarm/units/KU-win-045/build/evidence/{math.png,
literal.png, capture.ps1, analyze_math_png.py}`.

## Validated vs type-checked

Validated by execution:
- Linux: full workspace tests (1,313 passed), clippy (host and GNU target),
  GNU target check, fmt, release build.
- Windows host: MSVC release build, app launch with inline and block math,
  PrintWindow pixel capture (math color present, control absent, narrower
  rendered text), and the workspace test suite (kern-shell lib: 184 passed,
  1 ignored; the other targets pass except the two pre-existing/environmental
  failures listed under Gates).

Type-checked only:
- Nothing for this change on Windows: the shell, layout and core crates all
  build and test on the real host. The DirectWrite path is exercised by the
  Windows test suite; the GDI fallback's italic variant is covered by the
  native GDI tests.

## Open questions / limitations

- **No math font**: the normalized text uses the editor font (italic), not a
  math font; some Unicode math glyphs may be missing from Segoe UI and fall
  back per DirectWrite's font fallback.
- **No block layout for math**: display math is not centered and fractions are
  not stacked; `$$` fence lines are hidden like code fences, leaving their
  empty lines.
- **A formula is one atom** in the hidden view: it does not wrap internally, so
  an over-wide formula overflows (the revealed source wraps normally).
- **Line-scoped reveal is node-wide**: a caret on any line of a multi-line
  formula reveals the whole formula as source (good for editing, broader than
  the block-marker reveal).
- **Splitting**: multi-line block math normalizes each source line
  independently (a `\frac` split across lines degrades to the per-line
  fallback).
- Over-long formulas (> 4 KiB) are shown truncated, and unbalanced formulas
  are shown as source.
