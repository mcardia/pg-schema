---
title: Project save/load — Tasks
audience: [engineering, AI agents]
---

# Tasks: Project save/load

Execute in order. Each task is one commit / one red-green-refactor cycle.

- [x] 1. Docs: complete `docs/reference/model-files.md` — manifest, per-schema model file, and layout file field-by-field reference + versioning policy text
- [ ] 2. Docs: author the JSON Schemas in `docs/reference/` for every file kind, matching the reference
- [ ] 3. Core `project/`: canonical writer — file-set output with stable key order, fixed indentation, deterministic entity ordering, `formatVersion` stamping
- [ ] 4. Core: writer minimal-diff guarantees — per-schema file granularity, layout isolation, byte-identical resave, no connection details in output
- [ ] 5. Core: reader pass 1 — JSON Schema validation per file (schemas embedded at build time) with file + JSON path errors
- [ ] 6. Core: reader pass 2 — semantic validation over the assembled project (cross-references, identity uniqueness); save→load round-trip equality
- [ ] 7. Core: unknown-field tolerance and round-trip; newer-version refusal; migration functions for older supported versions
- [ ] 8. Core: dirty-state derivation from ADR-011 version pointers (cleared on save and on undo-to-saved)
- [ ] 9. Adapter-fs: atomic multi-file protocol — temp+fsync+rename, manifest-last commit point, failure cleanup; interruption-injection tests
- [ ] 10. Adapter-fs: error paths — not-writable, disk-full, partial-directory reads
- [ ] 11. App: save/save-as/load service on the background runtime; save-as onto non-empty directory confirmation; 200-table performance test (save < 1 s, load < 2 s, UI responsive)
- [ ] 12. App: recent-projects list via the app-level config mechanism — round-trip, missing-path flagging, corrupt-list reset
- [ ] 13. UI: native save-as/open dialogs, dirty indicator, save/discard/cancel close prompt, recent-projects menu
- [ ] 14. Docs gate (writer fields all documented + schema-covered) + README feature-summary update
