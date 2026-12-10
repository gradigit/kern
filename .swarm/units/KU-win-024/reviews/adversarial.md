# KU-win-024 adversarial review - packaging basics

- Unit: KU-win-024 (Windows packaging: manifest, icon, version resource, embed path, portable zip, CI artifact)
- Reviewer role: adversarial reviewer (subagent). Read-only on the repository; all experiments under `.swarm/scratch/KU-win-024/`.
- Date: 2026-12-10
- Inputs: `windows/AppManifest.xml`, `windows/kern.rc`, `windows/assets/kern.ico`, `windows/scripts/{gen-icon.py,package-windows.ps1}`,
  `windows/crates/kern-shell/{build.rs,build_support/resource.rs,tests/packaging.rs}`, `.github/workflows/windows.yml`,
  `.swarm/units/KU-win-024/{brief.md,plan.md,build/report.md}`.
- Method: static review; independent PNG/ICO decoding; independent XML parse; `gen-icon.py --check`; `cargo fmt --check`;
  and a mutation campaign that compiles the **real** `tests/packaging.rs` with `rustc --test` against a scratch mirror of
  `windows/` (`CARGO_MANIFEST_DIR` pointed at the mirror) and then breaks one fixture at a time. The mirror is a byte
  copy; no test code was changed. Probe binary: `.swarm/scratch/KU-win-024/packaging_probe`, mutations:
  `.swarm/scratch/KU-win-024/mutate.py`.
- Severity: S1 = blocks/corrupts normal use, S2 = significant and likely to bite, S3 = real gap in correctness or
  verification, S4 = minor/robustness/quality.
- Baseline: the unmodified mirror passes all 12 tests (`test result: ok. 12 passed`).

## Findings

### F-AR-001 - S3 - The ICO test never decodes the PNG data, so a broken icon passes (AC-3 partial miss)

- Confidence: high (demonstrated).
- Evidence: `tests/packaging.rs::check_png` validates signature, chunk bounds, CRCs, IHDR dimensions, IDAT presence and
  IEND placement - it never inflates IDAT, so it cannot tell whether the pixels decode. Brief AC-3 says "the embedded
  PNGs decode to those sizes".
- Repro: `.swarm/scratch/KU-win-024/mutate.py ico-corrupt-idat` flips one byte in the 48x48 entry's IDAT and recomputes
  that chunk's CRC (IHDR and all lengths unchanged). Independent check: `zlib.decompress(idat)` fails with
  `Error -3 while decompressing data: incorrect data check`. The real test suite still reports
  `test result: ok. 12 passed`.
- Expected: a PNG whose compressed stream cannot be decoded should fail the icon test. Actual: only IHDR/CRC structure
  is checked, so corrupt pixel data passes.
- Fix: inflate each IDAT (e.g. via a small dev-dependency or a std-only `zlib` is not possible in std - use a
  dev-dependency such as `miniz_oxide`/`png`, or shell out to the already-required `python3` only if acceptable) and
  assert the byte count is `height * (1 + width * channels)`; also assert IHDR bit depth 8, colour type 6 (or accepted
  set) and interlace 0, since Windows icon PNGs are picky about those too.

### F-AR-002 - S3 - The manifest test is substring/comment blind: several manifests Windows would ignore still pass

- Confidence: high (demonstrated).
- Evidence: the assertions in `manifest_is_well_formed_and_declares_per_monitor_v2` are `contains(...)` checks. The
  well-formedness helper ignores comments but the string checks do not, and no assertion pins the namespace of
  `dpiAware`/`longPathAware` (the `dpiAwareness` namespace check is short-circuited by its `|| ... >PerMonitorV2<` branch).
- Repro (each mutation was applied alone to the mirrored manifest; all kept the suite green, `12 passed`):
  - `manifest-dpi-ns`: `dpiAwareness` moved to `.../SMI/2019/WindowsSettings` (wrong namespace - Windows ignores it);
  - `manifest-dpiaware-ns`: `dpiAware true/pm` moved to the 2016 namespace (ignored on Win7/8.1);
  - `manifest-longpath-ns`: `longPathAware` moved to the 2005 namespace (ignored);
  - `manifest-comment-out`: both `dpiAwareness` and `longPathAware` elements commented out;
  - `manifest-publickey`: Common Controls `publicKeyToken` changed to `0000000000000000`;
  - `manifest-drop-old-supportedos`: Win7/8/8.1 GUIDs removed.
- Expected: a manifest with a wrong namespace, a commented-out setting or a wrong assembly identity should fail.
  Actual: passes. Note the wrong publicKeyToken case is not cosmetic - a dependent-assembly identity mismatch can make
  process startup fail with an activation-context error, which is exactly the class of bug this test should catch.
- Fix: parse the manifest with a real XML parser (dev-dependency) and assert element `local-name` + namespace URI +
  text for each setting, the full Common Controls identity (name, version, token, language), and all supportedOS GUIDs;
  or at minimum strip comments before the string checks and assert the namespace-qualified opening tag.

### F-AR-003 - S3 - The version/manifest resource test is comment blind, and no gate compiles `kern.rc` off Windows

- Confidence: high (demonstrated).
- Evidence: `version_resource_matches_the_crate_and_names_kern` and `rc_embeds_the_icon_and_the_application_manifest`
  only check that certain text occurs anywhere in `kern.rc`.
- Repro: `rc-comment-out` comments out `IDI_KERN ICON "assets/kern.ico"`, `1 RT_MANIFEST "AppManifest.xml"`,
  `FILEVERSION 0,1,0,0` and `VALUE "ProductName", "Kern"`. The suite still reports `12 passed`, although the compiled
  resources would have no icon and no manifest and the version block would lose its fixed version. A malformed
  VERSIONINFO (e.g. a missing `END`) is likewise invisible to every Linux gate; only a Windows build with a resource
  compiler would catch it.
- Expected: the test should fail when the resource lines are disabled. Actual: comments satisfy the substring checks.
- Fix: strip `//` and `/* */` comments before asserting; validate VERSIONINFO structure (one BEGIN/END pair, both
  `StringFileInfo`/`VarFileInfo` blocks, the 8-hex-digit block key matching the `Translation` value); and preferably
  compile the `.rc` in a gate (`windres` in CI or a Windows-only test) so syntax errors cannot hide.

### F-AR-004 - S3 - CI can publish a resource-less artifact: a missing `rc.exe` only warns and the package step does not verify

- Confidence: high (by construction; the unit report itself lists this as open question 4).
- Evidence: `build.rs` lines 51-54 return after `cargo:warning=` when no compiler is found; `.github/workflows/windows.yml`
  lines 55-57 run `package-windows.ps1 -SkipBuild`; the script (lines 63-72) only checks that the exe, LICENSE and
  README exist, never that the exe carries the icon/manifest/version resource. `actions/upload-artifact` then uploads
  the zip with `if-no-files-found: error`, which only checks existence.
- Repro: on a host without `rc.exe` (or with discovery failing - PATH and the SDK scan are the only mechanisms) run
  `cargo build --release` and the package step: the build succeeds with a warning and a zip without resources is
  uploaded. `mt.exe -inputresource:` would show nothing, but nothing in CI runs it.
- Expected: a package that is missing its manifest/icon/version should fail the job (that is the whole point of the unit).
  Actual: green job, deficient artifact.
- Fix: add a `-RequireResources` switch to the script (dump resources with `mt.exe` or check the version resource via
  `(Get-Item $exe).VersionInfo`) and use it in CI; or fail the build script when the target is a Windows release with
  `CARGO_PROFILE_RELEASE_*` - simplest is the package-step check.

### F-AR-005 - S3 - The embedded icon is never used by the app: `WNDCLASSW.hIcon` is null and no `WM_SETICON`

- Confidence: medium-high (code fact certain; exact Windows fallback is the only uncertainty).
- Evidence: `windows/crates/kern-shell/src/win32.rs:106` `hIcon: ptr::null_mut()`; `grep` finds no `LoadIcon`,
  `LoadImage` or `WM_SETICON` anywhere in `kern-shell/src`. `IDI_KERN` (101) is only in `kern.rc`.
- Expected: `kern-shell.exe` shows the Kern icon in Explorer (it will, from the exe resource) and, because the unit
  embeds an icon, in the title bar/taskbar/Alt-Tab. Actual: windows without an icon show the generic application icon
  in the title bar, taskbar and Alt-Tab; only the file/ shortcut icon comes from the exe resource.
- Fix: `LoadIconW(instance, MAKEINTRESOURCEW(101))` into `hIcon` (and `WM_SETICON` ICON_BIG/ICON_SMALL if a class icon
  is not enough). This is documented as an open question, but it is a user-visible miss for a packaging unit and the
  fix is a few lines.

### F-AR-006 - S3 - PNG-compressed entries below 256 are a compatibility risk on Windows 7 and classic icon APIs

- Confidence: low (UNVERIFIED - cannot be tested on this host).
- Evidence: `gen-icon.py` embeds 16/32/48/64/128 as PNG-compressed entries (only the 256 entry is universally supported as PNG). The manifest declares supportedOS down to Windows 7. Historically the shell only reliably reads PNG entries at 256x256 on Vista, and `LoadIcon`/`LoadImage` support for PNG entries has been version-dependent.
- Expected: the icon renders at every size on every OS the manifest claims. Actual: unknown; could silently fall back to the generic icon for small sizes on older Windows or when loaded through user32.
- Fix: encode entries <= 48 (better <= 128) as classic DIB (BITMAPINFOHEADER + BGRA + AND mask) and reserve PNG for 256; keep the PNG for 256. Add the Explorer/taskbar rendering check to the Windows bring-up checklist.

### F-AR-007 - S4 - The 48x48 entry is nearest-neighbour scaled from 64x64

- Confidence: high.
- Evidence: `gen-icon.py resize_nearest`; the source appiconset has no 48px asset (verified: 16/32/64/128/256/512/1024). Decoding the embedded 48 entry shows 5/47 adjacent columns and 4/47 adjacent rows duplicated - classic aliasing on a 4:3 ratio.
- Expected: a clean 48px icon. Actual: visibly jagged diagonals/curves. It is documented as an open question.
- Fix: add a designed 48px asset to the appiconset (the script then uses it verbatim), or use area averaging / Lanczos in the script.

### F-AR-008 - S4 - Latent `read_png` bug for RGB (colour type 2) sources

- Confidence: high (code reasoning); no impact today because every appiconset source is colour type 6.
- Evidence: `gen-icon.py read_png`: after filtering, an RGB row is expanded to RGBA (`line = rgba`) and then `prev = line`. The next row still uses `stride = width * channels` with `channels == 3`, so `up`/`up_left` index the 4-byte-per-pixel previous row with 3-byte-per-pixel offsets - every Up/Average/Paeth-filtered row after the first decodes to wrong pixels.
- Expected: adding a colour-type-2 PNG to the appiconset should still work (the IHDR check accepts colour 2). Actual: silently wrong pixels for filtered rows.
- Fix: expand to RGBA before storing `prev` (keep a separate `prev_raw` for reconstruction), or convert `channels` to 4 once RGB is expanded.

### F-AR-009 - S3 - `RC` is honoured for any target env, so a GNU cross-check can hard-fail instead of warning

- Confidence: medium.
- Evidence: `build.rs::find_resource_compiler` returns `RC` first regardless of `ResourceCompiler`; `resource.rs::compile_args` then passes windres-style arguments (`--input`, `--output-format=coff`) to whatever `RC` points at. In an MSVC developer prompt `RC` is normally `...\rc.exe`.
- Repro: on Windows, in a VS developer prompt, `set RC=...\rc.exe` and run `cargo check --workspace --target x86_64-pc-windows-gnu`: `rc.exe` is invoked with windres arguments, exits non-zero, and `build.rs` panics (`kern-shell: \`rc.exe\` failed compiling ...`) - a hard build failure, although the documented behaviour for a missing GNU resource compiler is a warning.
- Expected: the documented warning path. Actual: build failure.
- Fix: only use `RC` for the compiler it belongs to (e.g. `RC` for MSVC, `WINDRES` for GNU), or check the executable name and fall through to the warning when it does not match.

### F-AR-010 - S4 - No `cargo:rerun-if-env-changed=RC`

- Confidence: high.
- Evidence: `build.rs` watches only files (lines 28-36). Once `RC` is set, cargo will not re-run the script when it changes, so a stale resource object/decision is reused.

### F-AR-011 - S4 - The manifest has no `trustInfo`/`requestedExecutionLevel`

- Confidence: medium.
- Evidence: independent parse finds no `trustInfo` or `requestedExecutionLevel`. The exe is 64-bit, so UAC installer-detection/virtualization risk is low, and the default is effectively asInvoker, but an explicit `asInvoker` is the standard, deterministic declaration.
- Fix: add `<trustInfo><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/>...` in the asm.v3 namespace.

### F-AR-012 - S4 - `gen-icon.py --check` is not wired into CI or the tests

- Confidence: high.
- Evidence: `grep` finds `gen-icon` only in `plan.md`; the packaging test validates the checked-in ICO but not that it matches the generator. The checked-in ICO is currently up to date (I ran `python3 windows/scripts/gen-icon.py --check` -> exit 0).
- Expected: a stale or hand-edited `kern.ico` should be detected. Actual: it would pass silently. Also note `--check` byte-compares `zlib.compress(..., 9)` output, which can differ across zlib versions/platforms - wire it as a *regeneration* check with a normalising comparison or accept that risk.
- Fix: one CI step (Linux job) running the `--check` (and maybe a test that invokes the script if `python3` is present).

### F-AR-013 - S4 - Package staging directory is not cleaned and the artifact is labelled x64 unconditionally

- Confidence: medium.
- Evidence: `package-windows.ps1` lines 67-72 only create/copy into `target/package/Kern-<version>-windows-x64`; a stale file from an earlier run (same version) stays in the zip. `$Configuration` can be `debug`, and an ARM64 host would still produce a `-windows-x64` name.
- Fix: recreate the staging dir (`Remove-Item -Recurse -Force` guarded to the package dir) or stage into a fresh temp dir; derive the architecture label from `rustc -vV`/`$env:CARGO_BUILD_TARGET` or document x64-only.

## What held up

- **ICO container is genuinely valid.** Independent decoder: ICONDIR `reserved=0, type=1, count=6`; entries 16/32/48/64/128/256 ascending and contiguous; offsets/lengths cover the file exactly (83,244 bytes, no trailing data); every embedded PNG has a valid signature, matching IHDR dimensions, correct chunk CRCs, and IDAT that inflates to exactly `height*(1+4*width)` bytes. The 256 entry is stored as width/height byte 0. `gen-icon.py --check` regenerates the checked-in file byte for byte (deterministic on this host).
- **Manifest semantics are correct today** (the mutations above attack the test, not the current file): `PerMonitorV2` in the 2016 namespace, `true/pm` in the 2005 namespace, `longPathAware` in the 2016 namespace, Common Controls 6.0.0.0 with the correct publicKeyToken, Win10/11 GUID present plus Win7/8/8.1, identity version `0.1.0.0` matching the crate. Python ElementTree parses it without error.
- **The XML checker does catch what it is designed for:** lowercase `permonitorv2` fails, and an unclosed `<application>` fails with `</assembly> closes <application>`.
- **Resource gating on the target OS is correct:** non-Windows builds return before any tool lookup; a missing `windres` warns and continues (report logs show the exact warning on the GNU cross-check); there is no `process::exit`; arguments are passed as argv elements, so no shell quoting is involved; `/MANIFEST:NO` for MSVC is the right call when the manifest is already a `.res` resource.
- **`kern.rc` resource identities are right:** icon id 101, `RT_MANIFEST` 24 with id 1 (the id Windows reads), VERSIONINFO id 1, `StringFileInfo "040904b0"` matching `Translation 0x409, 1200`, FILEOS NT_WINDOWS32.
- **Scope discipline:** no source file outside OWN scope was changed; `windows/Cargo.toml`/`Cargo.lock` untouched and no dependency added (build.rs is std-only); `.swarm/program.md` was modified before the unit's files (08:33 vs 08:38+) and is not part of it.
- **Formatting:** `cargo fmt --all -- --check` passes (re-run here, exit 0).
- **CI wiring matches the script:** package step after the release build, upload globs `windows/target/package/*.zip`/`*.sha256` match where the script writes, and `if-no-files-found: error` is set.

## Verdict

**pass-with-findings.**

No S1/S2 defect was found in the shipped files: the manifest, ICO and version resource are correct as checked in, the resource gating degrades as documented, and the gates pass. The serious weaknesses are in verification (F-AR-001/002/003/004): the structural tests accept mutated manifests, a genuinely corrupt PNG and a commented-out resource manifest, and CI can publish a resource-less zip without failing. F-AR-001 is a literal miss of AC-3 ("the embedded PNGs decode"), so a strict reading of AC-3 would justify `fail`; the artifact itself is sound, hence pass-with-findings. F-AR-005 (icon never loaded) is the main product-level gap to schedule next.
