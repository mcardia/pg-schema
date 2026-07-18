# logging-errors.md — Logging and error-handling standard

How logging and errors work across all pg-schema code. Referenced by every spec; honored by all crates. Fulfills the PRD observability target: structured logs with error detail sufficient for actionable bug reports.

## Stack

| Need | Tool | Notes |
|---|---|---|
| Instrumentation | `tracing` | Spans + events with structured fields; the only logging API used in code |
| Subscriber / output | `tracing-subscriber` | `fmt` layer + `EnvFilter`; compact human format on stderr, verbose format to file |
| File output | `tracing-appender` | Daily-rotating file in the XDG state directory (`~/.local/state/pg-schema/logs/`) |
| Error types | `thiserror` | Typed error enums in `core` and adapters |

All free/OSS, pure Rust — consistent with ADR-006 and the tooling policy.

## Error-handling policy

- **Core and adapters expose typed errors** (`thiserror` enums) carrying machine-readable parameters — never pre-rendered user text. The UI maps error codes to i18n message keys (ADR-012, i18n spec); an error type without a mapped key is a defect caught by the i18n completeness gate.
- **`anyhow` (or equivalent dynamic error) is allowed only in `crates/app`** at the composition root; it never appears in `core`, adapters, or `ui` view-model logic.
- **No `unwrap`/`expect`/`panic!` on production paths.** `expect` is permitted only for true invariants, with the message stating why the invariant holds. Tests may unwrap freely.
- **Errors are logged once, where they are handled** — not at every propagation hop. The handling site logs the full chain (`source()` walk) at ERROR/WARN and attaches the structured context.
- **Degraded paths are WARN, not ERROR** (e.g., keyring unavailable, partial import skips): the app keeps working and says why.

## Logging conventions

- **English only**, always — logs are never localized (i18n spec non-goal).
- **Structured fields over interpolated strings:** `warn!(schema = %name, oid, "object skipped: insufficient privileges")` — never string-concatenated context.
- **Levels:**
  - `ERROR` — an operation failed and the user sees a failure; includes actionable detail.
  - `WARN` — degraded behavior the app survives (fallbacks, skips, corrupt-file recoveries).
  - `INFO` — lifecycle milestones: app start/stop, connect/disconnect, import/sync/save start and result (with counts and durations).
  - `DEBUG` — engine decisions useful for diagnosis (diff summaries, layout metrics, catalog resolution).
  - `TRACE` — per-item detail (per-statement, per-object); off by default.
- **Spans for units of work:** every background job (import, sync, drift, layout, save/load, fetch) runs inside a span named after the operation, carrying its key parameters (connection name, schema count, …); nested phases nest spans. Span close records duration.
- **Never log secrets:** no passwords, no keyring payloads, no connection strings containing credentials (ADR-004); TLS material never logged. Statement logging (TRACE) logs DDL/queries — safe by construction since the app never embeds credentials in SQL.
- **Never log user data at INFO or above:** row contents from data browsing appear only at TRACE and truncated.

## Output and configuration

- Default: `INFO` and above to stderr (compact); `DEBUG` and above to the rotating file (verbose, with span context).
- `RUST_LOG` (EnvFilter syntax) overrides both, per-module — e.g., `RUST_LOG=pg_schema_core::ddl=trace`.
- The log directory is stated in the bug-report guidance; a startup INFO line prints the active log-file path and app version.
- Log files contain no secrets by the rules above and are safe to attach to bug reports.

## What each layer logs

| Layer | Typical logging |
|---|---|
| `crates/core` | Engine decisions at DEBUG (pure functions log sparingly; results carry data instead) |
| `crates/adapter-*` | I/O boundaries: connect/disconnect, query timing, file writes, keyring access outcomes |
| `crates/ui` | User-action milestones at INFO; i18n fallbacks at WARN (once per key) |
| `crates/app` | Lifecycle, job orchestration spans, panic hook that logs and flushes before exit |
