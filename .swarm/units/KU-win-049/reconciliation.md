# KU-win-049 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | Per-event attribution recorded | `mix/*` totals in the build report | complete |
| AC-2 | No production behavior changed | shell-bench binary only | complete |
| AC-3 | No file outside OWN scope | kern-shell bin, .swarm | complete |

## Review disposition
- Orchestrator review: the change only adds timing around `app.handle` in a bench binary; the measured total still equals the row value.
