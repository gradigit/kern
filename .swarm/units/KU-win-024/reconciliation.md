# KU-win-024 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds on Linux | exit 0, no warnings | complete |
| AC-2 | GNU-target check succeeds | exit 0 with the intended windres warning | complete |
| AC-3 | structural tests: manifest, ICO, version, gating | 731 tests, 0 failures; 31 packaging tests with roxmltree namespace/exact values, ICO IDAT inflation + DIB validation, comment-aware rc macros, cross-file icon id; 16/16 adversarial mutations now fail | complete |
| AC-4 | package script + CI artifact | `package-windows.ps1` verifies ProductName/FileVersion before zipping, honors -Configuration, cleans stage; CI runs gen-icon --check and uploads the artifact | complete (Windows execution pending) |
| AC-5 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-6 | No file outside OWN scope | kern-shell, assets, rc, manifest, scripts, workflow, Cargo files, .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (no S1/S2). Mutation-blind tests fixed; CI resource-less zip guarded; icon loaded in WNDCLASSW; PNG small-icon policy fixed with DIBs.
- Technical: accept with follow-ups (no blocking). Medium resource-verification finding fixed; Lows fixed (trustInfo, --check in CI, RC rerun, discovery tests, version single-source, script robustness, RC target pinning, comments).
- Regression: pass-with-findings (advisory). Linux build byte-identical with an empty build.rs; no dependency churn beyond test-only dev-deps.
- Brainstorm: packaging completion (installer/signing), renderer R1, benchmark harness, bring-up checklist.

## Notes
- Windows-only validation outstanding: rc.exe/windres compilation, linker acceptance, resources in the exe, LoadIconW/DPI/long-path, PowerShell execution, the windows-latest job.
- 48px icon remains nearest-neighbour; the packaged README is the macOS-focused repo README.

Verdict: ACCEPTED (structural validation on Linux + Windows-target type check; Windows execution pending).
