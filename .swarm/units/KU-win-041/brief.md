# KU-win-041 brief

## Objective
Replace the GDI monospace text path with DirectWrite shaping and rendering on Windows: a `DirectWriteMetrics` implementing the `TextMetrics` shaping hooks via `IDWriteFactory`/`IDWriteTextFormat`/`IDWriteTextLayout`, and a painter drawing shaped runs into the existing window. Fall back to GDI on any COM failure. Validate on the real Windows host (build, launch, capture, E2E).

## Why
The renderer is the last major quality gap: GDI monospace cannot do proportional fonts, ligatures, real fallback, or correct cluster advances. The shaping seam already exists and is tested; this unit supplies the Windows backend. A Windows host with Rust 1.96 MSVC + VS 2022 is available through WSL interop, so this can be verified rather than type-checked.

## Non-goals
- No images/math/Mermaid (widgets stay placeholders).
- No bidi (documented limitation).
- No accessibility.
- No installer/signing.

## Environment notes
- Windows toolchain: `%USERPROFILE%\.cargo\bin\cargo.exe` (MSVC), VS 2022 Community installed.
- The Windows build tree used previously is `C:\kern-build` (copy sources there with tar from `~/Projects/kern/windows`, excluding `target`; do not delete anything).
- Interop works from WSL; a GUI window can launch and be captured with PrintWindow (see `C:\kern-build\e2e*.ps1` and the helper scripts already there).
- `windows-sys 0.101` does not expose DirectWrite; use the `windows` crate (a measured ~4.2 s marginal compile cost for the GNU target; MSVC is what will actually run).

## File scope
- OWN: `windows/crates/kern-shell/**`, `windows/crates/kern-layout/**` (only if the metrics trait needs a small addition), `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-041/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds on Linux.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: On the real Windows host, `cargo build --release -p kern-shell` succeeds and `kern-shell.exe` launches with the DirectWrite renderer active (report which path was used, e.g. a log line or the absence of the GDI fallback).
- AC-4: Headless tests pass, including:
  - UTF-16 cluster mapping from a recorded DWrite-style cluster map through `clusters_from_utf16` (replay fixtures, no COM needed);
  - the shaped run invariants (tiling, monotone advances, total advance) for replayed fixtures;
  - fallback policy: any COM creation failure returns the GDI path and never panics (injected-failure test around the abstraction that can be tested on Linux).
- AC-5: A Windows capture of the app rendering the 3.8 MB fixture (PrintWindow PNG) shows non-trivial text content, and the pixel-diff against the GDI build is recorded (the shaped build may differ; that is expected - document what changed).
- AC-6: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-7: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-041/build/report.md` with the DWrite pipeline, cluster mapping contract, fallback policy, Windows validation evidence (build/launch/capture), and limitations.
