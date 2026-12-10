# KU-win-027 finding triage (2026-12-11)

## Accepted (fix now)
- **F-TR-001 / F-AR-003 (Medium/S3)** Overlay contrast fails: high-contrast active find is white-on-yellow (1.07:1), dark active find 2.20:1, marker 3.36/4.22, selection-vs-background 1.96-2.94. Fix the palettes and extend the contrast test to every foreground/background pair the role mapping actually uses (text on find hit, text on active hit, marker on background, selection text on selection).
- **F-TR-002 / F-AR-004 (S3)** A newer-version config is loaded, then re-saved with its version after unknown fields were dropped. Fix: treat a future version as read-only (never save it), preserve unknown fields, or refuse to load it.
- **F-TR-003 / F-RR-006 / F-AR S4 (S3)** One unknown enum value resets the whole config to defaults. Fix per-field fallback (custom deserializer or `Option` fields with defaults) so one bad field does not discard the rest.
- **F-TR-004 / F-AR-001 (S3)** Settings are saved even when applying them failed, and normalization warnings are discarded. Fix: save only after a successful apply; surface warnings; keep app/plan/host state consistent on failure.
- **F-TR-005 / F-TR-006 / F-RR-001 (S3)** App metrics font and host paint font/brushes are rebuilt separately with no invariant, and a host failure is silent. Fix: one source of truth (host rebuilds from the same config) and handle failure.
- **F-AR-002 (S3)** Relative `XDG_CONFIG_HOME`/`HOME` is accepted, so config can follow the CWD. Fix: ignore relative values (XDG spec).
- **F-AR S4s** UTF-8 BOM resets all settings (strip before parse); unnormalized save can persist `null` floats that load rejects (normalize before save); the seeded randomized oracle is largely self-referential and its hit/composition assertions are vacuous (strengthen); the read-only-dir save test fails as root (skip or inject); `SettingsChanged` rebuilds/writes even when nothing changed (fast path).

## Deferred
- Settings UI surface, custom palette persistence/editor, readable-width layout margin (needs layout insets and hit-test fixes), line-ending display policy, Win32 dark-mode chrome - later units.
- DirectWrite backend, benchmark packet, Windows bring-up - later units.

## Rejected
- None.
