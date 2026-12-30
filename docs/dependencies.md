# Dependency policy

This document is the public dependency inventory and update policy for Kern.

## Summary

Kern's shipped macOS app target is intentionally small:

- no Electron or Tauri shell
- no WebView or browser runtime
- no npm or Node runtime dependency in the shipped app
- no third-party Swift package linked into the app target
- Swift, AppKit, TextKit, and Apple platform frameworks for the editor implementation

The current third-party dependency surface is test and tooling oriented.

## Direct dependencies

| Area | Dependency | Current policy | Where it is declared |
|---|---|---|---|
| App runtime | Apple SDK frameworks via Xcode | Provided by the selected Xcode/macOS SDK. Do not vendor. | `project.yml`, `KernApp/` |
| Snapshot tests | Point-Free SnapshotTesting | Exact direct version pin. Update only with snapshot test validation. | `project.yml` |
| Strict Markdown oracle | `cmarkgfm` plus transitive Python packages | Exact Python requirement pins for reproducible CommonMark/GFM semantic checks. | `spec-requirements.txt` |
| Benchmark CLI | Apple frameworks: ScreenCaptureKit, CoreGraphics, CoreMedia, ApplicationServices | System frameworks only; no external Swift packages. | `scripts/kern-bench/Package.swift` |
| Optional Mermaid renderer | Mermaid CLI (`mmdc`) or opt-in `npx @mermaid-js/mermaid-cli` | Optional user/maintainer external tool. Not bundled, not linked, and not required for the shipped app. Kern can use it only when explicitly configured, and cache hits/failures fall back to native rendering. | `KernApp/Sources/Editor/MarkdownRichAttachments.swift`, `scripts/eval-official-mermaid-renderer.sh`, `windows/crates/kern-shell/src/image/official.rs` |
| CI action | `actions/checkout` | Major-version Dependabot updates. | `.github/workflows/ci.yml` |
| Project generation | XcodeGen | Minimum version enforced by `project.yml`; CI installs from Homebrew when missing. | `project.yml`, `.github/workflows/ci.yml` |
| Release upload/verification | GitHub CLI | Maintainer-only release tool. Not required for normal contributors. | `docs/release/github-release-checklist.md`, `scripts/verify-github-release-asset.sh` |

## Windows / Rust workspace policy

The native Windows app is the `windows/` Cargo workspace: pure-Rust headless
crates (`kern-core`, `kern-layout`, `kern-view`) plus the Win32/DirectWrite
host (`kern-shell`) and `kern-bench`. The x64 MSVC release uses a static CRT
(`windows/.cargo/config.toml`). It uses no WebView, Electron or Tauri layer. `windows/Cargo.lock` is tracked and is the resolved
dependency source of truth; update it with Cargo, not by hand.

| Area | Dependency | Policy | Where it is declared |
|---|---|---|---|
| Text buffer | `ropey` 1.6.1 | Workspace pin with `default-features = false` so its line tree stays `\n`-only and matches Markdown line semantics. | `windows/Cargo.toml` |
| Markdown parser | `pulldown-cmark` 0.13.6 | Vendored under `windows/vendor/pulldown-cmark` and redirected with `[patch.crates-io]`; only documented allocation-capacity tuning is patched. Workspace dependency disables the unused default `html` and `getopts` features. | `windows/Cargo.toml`, `windows/vendor/pulldown-cmark/PATCHES.md` |
| Mixed-direction text | `unicode-bidi` 0.3.18 (MIT or Apache-2.0) | Resolve embedding levels in visible paragraphs. Reorder shaped clusters after wrapping. | `windows/crates/kern-layout/src/bidi.rs` |
| Cursor and editing | `unicode-segmentation` 1.14 | Extended grapheme boundaries across UTF-8 rope chunks. | `windows/crates/kern-core/Cargo.toml` |
| Windows text offsets | `str_indices` 0.4.4 | Count UTF-16 units for the clipboard and map positions for accessibility. Shares Ropey's existing dependency and enables SIMD without changing its line breaks. | `windows/crates/kern-shell/Cargo.toml` |
| Find and replace | `unicode-normalization` 0.1.26 | Fold accents for matching. | `windows/crates/kern-view/Cargo.toml` |
| Byte search | `memchr` 2.8 | Locate potential reference sections, skip unmatched ASCII text during Find and scan line endings in file codecs. | `windows/crates/kern-core/Cargo.toml`, `windows/crates/kern-view/Cargo.toml`, `windows/crates/kern-shell/Cargo.toml` |
| Inline label folding | `unicase` 2.10 | Direct pin for case-insensitive reference-label matching. | `windows/crates/kern-core/Cargo.toml` |
| Rich clipboard | `html5gum` 0.9.2 (MIT), Windows Rich Edit | HTML5 token and entity decoding, and native RTF formatting runs. No browser engine. | `windows/crates/kern-shell/src/clipboard/html.rs`, `windows/crates/kern-shell/src/win32/rtf.rs` |
| PNG images | `png` 0.17 | Pure-Rust PNG decoder on all platforms. | `windows/crates/kern-shell/Cargo.toml` |
| Settings and benchmark JSON | `serde` 1 (derive), `serde_json` 1 | Workspace lock pins; JSON schemas derive from Rust types. | `windows/crates/kern-shell/Cargo.toml`, `windows/crates/kern-bench/Cargo.toml` |
| Fixture identity | `sha2` 0.10 | Direct pin shared by shell benchmark metadata and `kern-bench`. | `windows/crates/kern-shell/Cargo.toml`, `windows/crates/kern-bench/Cargo.toml` |
| Windows APIs | `windows` 0.61, `windows-core` 0.61, `windows-sys` 0.101 | `cfg(windows)` dependencies for Win32, DirectWrite, system theme colors, DWM window captions, UI Automation, opt-in web images through WinHTTP and Windows Imaging Component decoding of JPEG, BMP, GIF and TIFF files. `windows-sys` sets the workspace MSRV to Rust 1.85. | `windows/crates/kern-shell/Cargo.toml` |
| Test-only helpers | `miniz_oxide`, `roxmltree`, `serde_json`, `serde` (replay testkit) | Test manifests declare these directly. The application also uses Serde for configuration and can include miniz_oxide through PNG decoding. | `windows/crates/kern-shell/Cargo.toml`, `windows/crates/kern-core/Cargo.toml`, `windows/crates/kern-layout/Cargo.toml` |

Windows contributors need Rust 1.85+ and the MSVC toolchain (PowerShell is
used by the per-user install scripts); the optional `x86_64-pc-windows-gnu`
check/clippy lane is used on Linux. The release app is built from the
`windows/` workspace and reinstalled after code changes.

After changing the Windows dependency graph, refresh
`windows/THIRD-PARTY-NOTICES.txt` with `python3 scripts/gen-notices.py`
from `windows/`. The generator matches the normal and build dependencies of
`kern-shell` for x64 MSVC against their locked source files, including the
vendored parser. The Windows packages also ship `COPYRIGHT-library.html`
from the Rust toolchain used for the release.

### Vendored `pulldown-cmark` policy

`windows/vendor/pulldown-cmark` keeps only the library `src/`, `build.rs`,
`LICENSE`, a stripped `Cargo.toml`, and `PATCHES.md` from the crates.io
0.13.6 source (MIT). Local patches are restricted to the
allocation-capacity tuning documented in `PATCHES.md`; no parsing rules,
event order, spans, or token semantics may diverge from the upstream
version. Application-specific Markdown behavior belongs in `kern-core`, not
the vendor tree.

When updating or re-vendoring the parser:

1. update the workspace dependency and lock file together;
2. re-copy the upstream library files for the exact new version and reapply
   the documented capacity patch in `PATCHES.md`;
3. run the Windows workspace test suite (which includes
   `kern-core/tests/spec_conformance.rs` over the pinned CommonMark/GFM
   corpus), the strict `./scripts/test-markdown-spec-conformance.sh` lane,
   host + GNU clippy/check and formatting checks;
4. record the measured parse allocation/output evidence if capacity tuning
   changed, and keep the dependency table above accurate.

## Swift package policy

`project.yml` is the source of truth for XcodeGen-generated project structure.

`KernTextKit.xcodeproj/` is generated and intentionally ignored, so Xcode's generated `Package.resolved` inside that bundle is not tracked. The direct SnapshotTesting dependency is therefore pinned in `project.yml` with an exact version. If SwiftPM reproducibility becomes a release blocker, prefer one of these explicit changes instead of quietly committing generated project output:

1. keep the generated project ignored and pin direct package versions in `project.yml`, or
2. introduce a dedicated tracked Swift package/test manifest with a tracked lockfile, or
3. deliberately unignore and track the generated Xcode SwiftPM resolution file with a documented maintenance rule.

Do not commit the whole generated Xcode project just to preserve package resolution.

## Python oracle policy

Strict CommonMark/GFM conformance tests use `scripts/spec_oracle_render.py`, which imports `cmarkgfm`.

The required Python parser stack is pinned in `spec-requirements.txt`. Test scripts install that file into the local `.venv-spec/` environment and reinstall it when any pinned package drifts.

When Dependabot proposes a Python oracle dependency bump:

1. run `./scripts/test-markdown-spec-conformance.sh`
2. update `docs/plans/markdown-spec-failure-tracker.md` with the latest run evidence if behavior changed or if the release gate depends on the run
3. do not merge the bump if semantic output changes without a deliberate tracker update

## Tooling policy

Required contributor tools are:

- macOS 14+
- Xcode 26.2+
- XcodeGen 2.45+
- Python 3 with `venv` and `pip` for strict spec checks

Release maintainers additionally need:

- GitHub CLI for release asset upload/download verification
- `hdiutil`, `spctl`, and `shasum` from macOS command-line tools

Optional high-fidelity Mermaid rendering additionally needs one of:

- a configured `mmdc` command or absolute path in Kern Settings;
- or explicit `npx` opt-in in Kern Settings / `KERN_OFFICIAL_MERMAID_USE_NPX=1`.

This is not a bundled dependency. If unset, Kern keeps using native Mermaid
rendering and official external mode displays native fallback output. When it is
configured, Kern supplies a stable subprocess PATH for Homebrew, `/usr/local`,
and system tools so `npx` can locate `node` even when Kern is launched outside a
login shell.

Official Mermaid rendering also supports an optional Puppeteer config file via
Kern Settings or `KERN_OFFICIAL_MERMAID_PUPPETEER_CONFIG_FILE`. Kern passes that
path to Mermaid CLI with `--puppeteerConfigFile`/`-p`; it does not create,
validate, or bundle Puppeteer configuration itself. The configured renderer
command and Puppeteer config path are part of the cache identity so changing
either value cannot silently reuse stale official-rendered PNGs.

The Settings “Clear official Mermaid cache” action removes only Kern-generated
cache artifacts (`.work-*` scratch directories and generated hash PNGs). It does
not delete arbitrary user files placed in the configured cache directory.

On [Windows](../windows/USAGE.md#diagrams), Kern searches the Windows
PATH for the requested executable or Node command shim in Official
External mode. `KERN_OFFICIAL_MERMAID_RENDERER_COMMAND` takes priority
over the saved command. `KERN_OFFICIAL_MERMAID_CLI_VERSION` selects the
version used with npx (default `11.15.0`). The cache location and timeout
accept `KERN_OFFICIAL_MERMAID_CACHE_DIR` and
`KERN_OFFICIAL_MERMAID_RENDER_TIMEOUT_SECONDS`. Windows cleans up each
render's working directory on return. Clear cache leaves directories alone.

## Update workflow

For dependency updates:

1. update the manifest or requirement file
2. regenerate the Xcode project with `xcodegen`
3. run the contributor baseline from `docs/release/release-validation-gate.md`
4. run any dependency-specific lane listed above
5. update this document if the dependency surface or policy changed

## What does not belong in the repo

Do not commit:

- generated Xcode projects or DerivedData
- local Python virtualenvs
- benchmark outputs
- packaged app artifacts, DMGs, archives, dSYMs, or xcresult bundles
- optional external renderer scratch outputs under `benchmark-archive/`
- optional official Mermaid PNG cache outputs under user caches or ignored
  `test-results/official-mermaid-cache/`
- local Forge/session/handoff files
- maintainer-private research scratch files
