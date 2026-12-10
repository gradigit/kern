# KU-win-024 technical review - Windows packaging basics

Reviewer: subagent (technical review) · Date: 2026-12-10 · Repo: `~/Projects/kern`
Scope: `windows/AppManifest.xml`, `windows/kern.rc`, `windows/assets/kern.ico`,
`windows/scripts/{gen-icon.py,package-windows.ps1}`, `windows/crates/kern-shell/{build.rs,build_support/resource.rs}`,
`windows/crates/kern-shell/tests/packaging.rs`, `.github/workflows/windows.yml`, `.swarm/units/KU-win-024/{brief,plan,build/report}.md`.
Read-only review; the only files I wrote are under `.swarm/scratch/KU-win-024/` and this review.

Severity: **High** blocks acceptance or breaks the artifact/gates · **Medium** real gap to fix before the
artifact is relied on · **Low** robustness, maintainability or documentation nit.
Confidence: how sure I am the finding is real (High/Medium/Low), independent of severity.

## Gates reproduced on this host

| Check | Result |
|---|---|
| `cargo test --workspace --no-fail-fast` (windows/) | **53 suites, 712 tests passed** - matches the report exactly |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo clippy ... --target x86_64-pc-windows-gnu -- -D warnings` | clean; only the intended `cargo:warning` about missing `windres` |
| `cargo check --workspace --target x86_64-pc-windows-gnu --locked` | clean, same warning |
| `cargo build --release --locked` | clean |
| `cargo fmt --all -- --check` | clean |
| `python3 windows/scripts/gen-icon.py --check` | `up to date (83244 bytes)` |
| Independent ICO decode (scratch script) | all 6 entries inflate via zlib to 16/32/48/64/128/256; directory offsets contiguous; 16/32/64/128/256 are byte-identical to the appiconset sources |
| `ElementTree` parse of `AppManifest.xml` | parses (root `{urn:schemas-microsoft-com:asm.v1}assembly`) |
| PyYAML parse of `windows.yml` | valid |

Not runnable here (unchanged from the report): `rc.exe`/`windres` compilation, `link.exe`/GNU link with the
resource object, PowerShell execution, the `windows-latest` job, and Explorer icon rendering.

Note: a first `cargo test --workspace` run launched concurrently with the clippy/GNU-check builds reported 19
targets failed; a clean sequential rerun passed 712/712. I attribute that to resource contention on this shared
machine, not to the repo, and found no failing test in the rerun.

## Findings

### F-TR-001 - Manifest has no `trustInfo`/`requestedExecutionLevel`
- Severity: **Low** · Confidence: **High**
- Evidence: `windows/AppManifest.xml:16-43` (no `trustInfo`); `windows/crates/kern-shell/src/win32.rs:91-96`
- Expected: a desktop app manifest states its elevation intent explicitly:
  `<trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo>`.
- Actual: nothing. The app is an ordinary as-invoker GUI app, so it works today; but Windows' installer
  detection heuristics explicitly target executables "without a requestedExecutionLevel manifest", and
  file/registry virtualization decisions also key off it. The x64 artifact is mostly spared (installer
  detection is documented for 32-bit binaries), which is why I rate this Low rather than Medium - but a
  32-bit/ARM32 build would inherit the problem, and it is the documented baseline.
- Fix: add the `trustInfo` block and assert `requestedExecutionLevel level="asInvoker"` in `tests/packaging.rs`.

### F-TR-002 - Package/CI step never verifies the exe actually has resources
- Severity: **Medium** · Confidence: **High**
- Evidence: `windows/scripts/package-windows.ps1:60-65` (checks only that the exe exists);
  `.github/workflows/windows.yml:55-57`; `windows/scripts/smoke-windows.ps1:64-87`; build report open question 4
  (`.swarm/units/KU-win-024/build/report.md:153-155`)
- Expected: the release artifact is only produced when the manifest/icon/version resource really landed in
  `kern-shell.exe`.
- Actual: `build.rs` deliberately treats a missing `rc.exe`/`windres` as a warning
  (`windows/crates/kern-shell/build.rs:51-54`), and the package step blindly zips whatever exe exists. On a
  runner where the SDK scan fails (`build.rs:117-147`), CI uploads a resource-less zip with a green check -
  the exact failure mode this unit exists to prevent.
- Fix: in `package-windows.ps1` after resolving `$exe`:
  `$info = (Get-Item $exe).VersionInfo; if ($info.ProductName -ne 'Kern' -or $info.FileVersion -ne $version) { throw ... }`
  (optionally behind `-AllowMissingResources` for local experiments). That single check covers the version
  resource; a Windows-only `mt.exe -inputresource:$exe;#1` or `Get-Item $exe | Select -Expand VersionInfo`
  assertion can cover the manifest. The report already suggests `-RequireResources`; make it the default.

### F-TR-003 - Icon freshness (`--check`) is never exercised
- Severity: **Low** · Confidence: **High**
- Evidence: `windows/scripts/gen-icon.py:196-201`; `.github/workflows/windows.yml:33-49`;
  `windows/crates/kern-shell/tests/packaging.rs:191-258`
- Expected: CI fails when `windows/assets/kern.ico` no longer matches the appiconset + generator.
- Actual: `--check` exists and passes locally, but nothing invokes it. The Rust test validates the checked-in
  ICO in isolation, so a changed `AppIcon.appiconset` (or a hand-edited icon) passes CI silently.
- Fix: add `python scripts/gen-icon.py --check` to the Windows job (Python is preinstalled on
  `windows-latest`). Caveat: the generated 48x48 entry is `zlib.compress`ed (`gen-icon.py:126`), so byte equality
  depends on the zlib build; if that ever flakes across Python versions, compare per-entry IHDR sizes plus the
  verbatim entries instead.

### F-TR-004 - No `cargo:rerun-if-env-changed=RC`
- Severity: **Low** · Confidence: **High**
- Evidence: `windows/crates/kern-shell/build.rs:28-36` (rerun list), `:90-93` (`RC` override)
- Expected: after installing a resource compiler or setting `RC`, cargo reruns the build script.
- Actual: only files are watched. A build that warned "no windres" is reused after `RC` changes, so the
  resources silently stay unembedded until a file is touched or `cargo clean`.
- Fix: `println!("cargo:rerun-if-env-changed=RC");` (optionally also `WindowsSdkDir`/`WindowsSDKVersion`).

### F-TR-005 - Resource-compiler discovery is untested
- Severity: **Low** · Confidence: **High**
- Evidence: `windows/crates/kern-shell/build.rs:90-147`; `windows/crates/kern-shell/build_support/resource.rs:98-195`;
  `windows/crates/kern-shell/tests/packaging.rs:357-379`
- Expected: the risky part of the gating (where `rc.exe`/`windres` is found) is covered like the rest.
- Actual: only the pure command/warning formatting is shared and unit-tested. `find_in_path` and
  `find_msvc_rc` live in `build.rs`, which is not a test target, and the test merely greps `build.rs` for strings.
- Fix: move the discovery into `build_support/resource.rs` as pure functions over injected inputs
  (`fn find_in_path(path: &OsStr, name: &str)`, `fn find_msvc_rc(sdk_dir: Option<&OsStr>, sdk_version: &OsStr, program_files_x86: Option<&OsStr>)`)
  and test them against fake directories in a scratch dir.

### F-TR-006 - ICO test never decodes the PNG pixel data
- Severity: **Low** · Confidence: **High**
- Evidence: `windows/crates/kern-shell/tests/packaging.rs:262-310`
- Expected (brief AC-3): "the embedded PNGs decode to those sizes".
- Actual: the test walks chunks, verifies lengths/CRCs, IHDR dimensions and IEND, but never inflates IDAT. A
  PNG whose IDAT is corrupt or actually holds a different image passes as long as IHDR says the right size.
  (My independent decode shows the checked-in file is fine today - all six entries inflate to the expected
  row counts - so this is a test-strength gap, not a product defect.)
- Fix: add a small dev-dependency (`miniz_oxide` or `flate2`) and inflate each IDAT, asserting
  `raw.len() == height * (width * channels + 1)`; dev-dependencies don't affect the shipped binary or the
  build-script dependency policy.

### F-TR-007 - Manifest test's namespace assertion is vacuous
- Severity: **Low** · Confidence: **High**
- Evidence: `windows/crates/kern-shell/tests/packaging.rs:55-61`
- Expected: assert that `dpiAwareness` (and `longPathAware`) use the 2016 WindowsSettings namespace - a wrong
  `xmlns` makes Windows ignore the setting entirely.
- Actual: `manifest.contains("<dpiAwareness xmlns=...2016...>PerMonitorV2</dpiAwareness>") || manifest.contains(">PerMonitorV2</dpiAwareness>")`
  - the fallback makes the check pass regardless of namespace. `dpiAware`/`longPathAware` are only checked as
  prefix + value.
- Fix: drop the `||` fallback (or assert the wrong namespace is absent), or parse with a real XML parser and
  compare local name + namespace URI.

### F-TR-008 - Version is duplicated in three places and only test-enforced
- Severity: **Low** · Confidence: **High**
- Evidence: `windows/kern.rc:15-17,30,35`; `windows/AppManifest.xml:17`; `windows/Cargo.toml:12`;
  `windows/crates/kern-shell/tests/packaging.rs:33-44,76-80`
- Expected: one source of truth; a version bump cannot leave a stale resource behind.
- Actual: all three agree today (`0.1.0` / `0,1,0,0` / `0.1.0.0`) and the tests catch drift - good - but the sync
  only runs at test time, and the helpers assume a strictly numeric semver: `numeric_version()` panics on
  `0.2.0-beta.1`, and the manifest assertion would build the invalid `version="0.2.0-beta.1.0"`.
- Fix: have `build.rs` write a tiny `kern-version.h` from `CARGO_PKG_VERSION` and `#include` it in `kern.rc`
  (and template the manifest identity); at minimum make the test split on `.`/`-`/`+` and fail with a clear
  message when the version is not numeric.

### F-TR-009 - Packaging script has unguarded assumptions
- Severity: **Low** · Confidence: **High**
- Evidence: `windows/scripts/package-windows.ps1:31,42-47,49-53,60,67-68`
- Expected: `-Configuration` is consistent with what is built; the staged folder contains exactly this run's files.
- Actual:
  - (a) `-Configuration debug` still runs `cargo build --release` (line 52) but packages
    `target\debug\kern-shell.exe` (line 60) - a stale/wrong exe is zipped.
  - (b) the stage dir is created with `-Force` but never cleaned, so files removed from the script linger in
    later zips for the same version.
  - (c) the artifact name hardcodes `windows-x64` even on another host architecture.
  - (d) `$metadataJson | ConvertFrom-Json` assumes `cargo metadata` prints a single line.
- Fix: build with `--profile $Configuration` (or reject anything but `release`), `Remove-Item -Recurse -Force`
  the stage dir first, derive the arch from `rustc -vV`/`$env:CARGO_BUILD_TARGET`, and
  `(& cargo metadata ... | Out-String) | ConvertFrom-Json`.

### F-TR-010 - Small icon entries are PNG-compressed
- Severity: **Low** · Confidence: **Medium**
- Evidence: `windows/scripts/gen-icon.py:24,163-174`; report `.swarm/units/KU-win-024/build/report.md:137`
- Expected: the widest compatibility for Explorer/taskbar/title-bar lookups.
- Actual: every entry (16/32/48/64/128/256) is a PNG. PNG entries are officially a Vista+ 256x256 feature;
  small PNG entries work in modern Explorer but are known to fail in some icon consumers (older shell paths,
  some .NET/`ExtractIcon` users). The report honestly lists this as a Windows bring-up check.
- Fix: emit 32-bit BMP/DIB entries for <= 48 (or all < 256) and keep PNG only for 256, or validate the current
  choice on Windows before shipping.

### F-TR-011 - `windres` target architecture is not pinned
- Severity: **Low** · Confidence: **Medium**
- Evidence: `windows/crates/kern-shell/build_support/resource.rs:60-69`; `windows/crates/kern-shell/build.rs:94-100`
- Expected: the COFF machine type matches the cargo target.
- Actual: `--output-format=coff` inherits whatever windres was configured for. A 32-bit (`i686-w64-mingw32`)
  windres on PATH for an `x86_64-pc-windows-gnu` build emits i386 COFF, which the x64 linker rejects - and
  because detection is presence-only, this turns the "warn and continue" path into a hard failure.
- Fix: pass an explicit target derived from `CARGO_CFG_TARGET_ARCH` (`--target=pe-x86-64`, `pe-i386`,
  `pe-aarch64`), and keep the warning path only for a genuinely missing tool.

### F-TR-012 - Manifest comment/report overstate two settings
- Severity: **Low** · Confidence: **High**
- Evidence: `windows/AppManifest.xml:6-9`; report `.swarm/units/KU-win-024/build/report.md:64-66`;
  `windows/crates/kern-shell/src/win32.rs:34-36,96,588`
- Expected: comments describe what the settings actually do.
- Actual:
  - `dpiAware=true/pm` is a Windows 8.1 fallback; Windows 7 understands only `true`, so "fallback for
    Windows 7/8.1" is half right.
  - `longPathAware` alone does not lift MAX_PATH: the machine's `LongPathsEnabled` policy is also required.
  - the shell statically imports `GetDpiForWindow` and `SetProcessDpiAwarenessContext` (Windows 10 1607/1703),
    so the exe cannot start on Windows 7/8.1 despite their `supportedOS` GUIDs - the "supportedOS" list is
    informational, not a compatibility guarantee.
- Fix: correct the wording in the manifest comment and the report; if pre-Win10 support is genuinely intended,
  load the DPI entry points dynamically and drop the older GUIDs otherwise.

## Strengths

- **Gating design is clean and dependency-free.** The decision logic (`ResourceCompiler`, exact compiler and
  linker command lines, the warning text) is a pure module shared by `build.rs` and the test binary via
  `#[path]` (`build_support/resource.rs`), so the gating is unit-tested on any host with no new crate. The split
  between "missing tool = warning" and "tool present but failed = hard error" is the right one, `RC` is a
  documented override, and the MSVC SDK scan is a pragmatic fallback when `PATH` lacks `rc.exe`.
- **`rerun-if-changed` covers every resource input** (`build.rs:28-36`): rc, manifest, icon, build script and
  the support module.
- **Manifest contents are correct where it matters**: PerMonitorV2 plus the 8.1 fallback, `longPathAware`,
  Common Controls 6.0.0.0 with the right public key token, Win7-Win10 `supportedOS` GUIDs, and the 2016/2005
  namespaces are all right; the runtime `SetProcessDpiAwarenessContext` call matches the manifest.
- **Version agreement**: rc (`FILEVERSION`/`PRODUCTVERSION`/strings), manifest identity and the crate all say
  0.1.0 today, and the tests compare the rc and the manifest against `CARGO_PKG_VERSION` - drift cannot pass
  `cargo test`.
- **Icon pipeline**: stdlib-only generator, deterministic layout, verbatim source PNGs, a real `--check` mode,
  and a checked-in ICO whose directory/offset/CRC fields I independently verified; all six entries really
  inflate to the declared sizes, and 16/32/64/128/256 are byte-identical to the appiconset.
- **Packaging**: version from `cargo metadata` rather than a regex, `--locked` build, a staged versioned folder,
  `USAGE.md` whose shortcuts match `shell_shortcut` (`app.rs:2140-2152`), SHA-256 next to the zip, printed
  artifact path, and a CI upload with `if-no-files-found: error` at the same path the script writes.
- **Tests are independent**: every test reads static files, writes nothing, and is parallel-safe; the 12-test
  packaging binary count in the report is exact (6 in `packaging.rs` + 6 in the shared module).
- **Docs/report honesty**: the report separates what was validated from what can only be checked on Windows,
  and every claim I could reproduce held (712 tests, ICO size/entries, `--check`, ElementTree parse, YAML,
  clippy/fmt/check). The open questions (hIcon null, 48px scaling, rustup GNU windres, rc discovery in CI,
  macOS README, signing) are real, and #4 is the one I would act on first.
- **Scope**: `git status` shows only the unit's files plus the pre-existing `.swarm/program.md` bookkeeping
  and the older `windows/.swarm` scratch from KU-win-011/021/023; `windows/Cargo.toml`/`Cargo.lock` are
  genuinely untouched.

## Verdict

**Accept with follow-ups - no blocking findings.** All gates reproduce on this host, the design is
maintainable and dependency-free, and the report is honest about what remains Windows-only. Before the CI
artifact is trusted I would fix **F-TR-002** (assert the resources are in the exe before zipping) and, cheaply,
**F-TR-003** and **F-TR-004**; the rest are robustness/documentation improvements. The parts I could not
validate here - `rc.exe`/`windres` compilation, the link step, PowerShell execution and Explorer rendering -
remain exactly as the report lists them.
