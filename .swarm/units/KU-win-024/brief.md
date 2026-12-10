# KU-win-024 brief

## Objective
Make the Windows app packageable: an application manifest (PerMonitorV2 DPI, long paths, common controls v6), an `.ico` generated from the existing app icon assets, a Windows version resource, a resource-embedding build path, a portable-zip packaging script, and a CI artifact step.

## Why
There is no manifest, icon, version resource, or package today. Without them the app has default DPI awareness, a generic icon, no version metadata, and no distributable artifact.

## Non-goals
- No installer (MSIX/Inno/WinGet manifest) yet; portable zip first.
- No code signing.
- No renderer changes.

## File scope
- OWN: `windows/crates/kern-shell/**`, `windows/assets/**`, `windows/kern.rc`, `windows/AppManifest.xml`, `windows/scripts/**`, `.github/workflows/windows.yml`, `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-024/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds on Linux.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including structural tests that:
  - the manifest is well-formed XML with `dpiAwareness`/`dpiAware` PerMonitorV2, `longPathAware`, and the common-controls dependency;
  - `kern.ico` has a valid ICONDIR header with at least 16/32/48/256 entries and the embedded PNGs decode to those sizes;
  - the version resource declares the same version as the crate and the product name Kern;
  - the resource build path is gated so a Linux/GNU build without `windres` still succeeds with a documented warning.
- AC-4: `windows/scripts/package-windows.ps1` builds the release exe, copies it with LICENSE/README/a usage note into a versioned folder, zips it, and prints the artifact path; the CI workflow uploads that artifact on `windows-latest`.
- AC-5: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-6: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-024/build/report.md` with the manifest contents, icon generation, resource gating, package layout, and what can only be validated on Windows.
