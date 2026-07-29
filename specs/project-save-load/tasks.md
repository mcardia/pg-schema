---
title: Project save/load — Tasks
audience: [engineering, AI agents]
---

# Tasks: Project save/load

Execute in order. Each task is one commit / one red-green-refactor cycle.

- [x] 1. Docs: complete `docs/reference/model-files.md` — manifest, per-schema model file, and layout file field-by-field reference + versioning policy text
- [x] 2. Docs: author the JSON Schemas in `docs/reference/` for every file kind, matching the reference
- [x] 3. `core`/`adapter-pg`: extension introspection — a new `Extension` domain type (`crate::model`) and a `pg_extension` query (non-system-schema filter, matching the manifest's own documented `nspname !~ '^pg_' AND nspname <> 'information_schema'` rule), wired into the import/save pipeline so the manifest's `extensions` array has a real source; deliberately deferred by reverse-engineering to this feature (`crates/adapter-pg/src/introspection.rs`'s own module doc, commit `2683d45`) but never scheduled here until this task closes the gap
- [x] 4. Core `project/`: canonical writer — file-set output with stable key order, fixed indentation, deterministic entity ordering, `formatVersion` stamping
- [ ] 5. Core: writer minimal-diff guarantees — per-schema file granularity, layout isolation, byte-identical resave, no connection details in output
- [ ] 6. Core: reader pass 1 — JSON Schema validation per file (schemas embedded at build time) with file + JSON path errors
- [ ] 7. Core: reader pass 2 — semantic validation over the assembled project (cross-references, identity uniqueness); save→load round-trip equality
- [ ] 8. Core: unknown-field tolerance and round-trip; newer-version refusal; migration functions for older supported versions
- [ ] 9. Core: dirty-state derivation from ADR-011 version pointers (cleared on save and on undo-to-saved)
- [ ] 10. Adapter-fs: atomic multi-file protocol — temp+fsync+rename, manifest-last commit point, failure cleanup; interruption-injection tests
- [ ] 11. Adapter-fs: error paths — not-writable, disk-full, partial-directory reads
- [ ] 12. App: save/save-as/load service on the background runtime; save-as onto non-empty directory confirmation; 200-table performance test (save < 1 s, load < 2 s, UI responsive)
- [ ] 13. App: recent-projects list via the app-level config mechanism — round-trip, missing-path flagging, corrupt-list reset
- [ ] 14. UI: native save-as/open dialogs, dirty indicator, save/discard/cancel close prompt, recent-projects menu
- [ ] 15. Docs gate (writer fields all documented + schema-covered) + README feature-summary update
