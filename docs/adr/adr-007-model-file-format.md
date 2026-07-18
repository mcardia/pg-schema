---
title: "ADR-007 — Model/project file format: directory of schema-validated JSON files"
status: Accepted
---

# ADR-007 — Model/project file format: directory of schema-validated JSON files

## Context

The saved project is pg-schema's durable artifact: the schema model (every PostgreSQL entity type) plus the user's diagram layout (FR-004). The PRD requires atomic saves — a crash never corrupts a model — and users (DBAs and developers) will version their models in git themselves. Model and layout change at different rhythms: re-importing changes the model; dragging a table changes only the layout. The operator added a decisive force: the format must be as **AI-friendly** as possible, with thorough documentation, so that third parties can build MCP servers over it or simply ask an AI to edit the files directly.

---

## Decision drivers

- Atomic, corruption-free saves (PRD non-functional target)
- Git-friendliness: meaningful diffs when users version their models
- AI/MCP editability: documented, schema-validated, context-window-friendly plain text
- Forward compatibility: files written today must open in future versions
- Scale: a 200-table model must load and save fast and stay editable
- Human readability and inspectability
- Clean separation of model vs layout

---

## Considered options

### A. Project directory of pretty-printed JSON files (model split per database schema, layout separate)
- **Most Native:** Plain files plus `serde_json` — the most standard Rust serialization path there is.
- **Most Used:** JSON is the most interoperable structured format and the one LLMs and MCP tooling handle best; directory-per-project is the norm in modern developer tools.
- **Future-Proof:** A `formatVersion` field per file with additive evolution; any tool or AI can read and write it; nothing proprietary.
- **Pros:** Small, meaningful git diffs — moving a table touches only the layout file, changing one schema touches one model file; each file is small enough to fit an AI context window, so external edits stay focused and low-risk; atomicity via write-temp-then-rename per file; human-inspectable; model/layout separation is structural.
- **Cons:** A project is a directory, not one file — sharing means a folder or a user-made archive; multi-file consistency requires a manifest and careful write ordering.

### B. Single JSON file per project
- **Most Native:** The same serde path in its simplest arrangement.
- **Most Used:** The DbSchema approach (a single `.dbs` XML file).
- **Future-Proof:** Workable with a version field.
- **Pros:** One artifact to copy or back up; trivially atomic (one rename); simplest implementation.
- **Cons:** At 200+ tables the file is huge — it overflows AI context windows and makes AI edits risky; every save rewrites everything; git diffs interleave layout drags with schema edits into noise; merge conflicts are practically unresolvable.

### C. SQLite single-file database
- **Most Native:** The industry standard for desktop application documents.
- **Most Used:** Ubiquitous — as an application format, not a user-facing model format.
- **Future-Proof:** An extremely stable format that nonetheless locks users into tooling for inspection.
- **Pros:** True transactional saves for free; scales effortlessly; a single file.
- **Cons:** Binary — git diffs are dead, human inspection is dead, and direct AI editing is impossible (an MCP would need a database driver instead of reading a file); a C dependency, against the pure-Rust-beyond-Qt preference (ADR-006); a PostgreSQL tool storing its models in SQLite is a poor signal.

Rejected early: **custom binary** (all costs, no benefit), **YAML** (whitespace fragility and spec complexity — worse for AI round-tripping than JSON), **TOML** (poor fit for deeply nested models).

---

## Decision

A pg-schema project is a **directory of pretty-printed JSON files**: one model file per database schema, a separate layout file, and a manifest — governed by four standing rules:

1. **Published JSON Schema:** every file kind ships with a formal JSON Schema and a written format specification in `docs/reference/`; every file carries a `formatVersion`.
2. **Canonical serialization:** stable key ordering, fixed indentation, deterministic array ordering — any edit, by the app, a human, or an AI, produces a minimal diff, and round-tripping never reformats unrelated lines.
3. **Strict reader with actionable errors:** files are validated against the schema on load, with precise error reporting (path to the offending field) — externally edited files are a supported input, not an accident.
4. **PostgreSQL vocabulary as format vocabulary** (per ADR-003): field names use the terminology AIs and DBAs already know.

**Rationale:** Option A is the only option that satisfies the git and AI drivers simultaneously: per-file granularity gives both humans and AIs small, focused, diffable units of change, while JSON plus a published schema turns third-party editing (MCPs, direct AI edits) into a validated, supported path. The single-file option collapses at scale for both git and AI use; SQLite is disqualified outright by the AI-editability driver. Atomicity — SQLite's one advantage — is recovered with temp-file-plus-rename and a manifest.

---

## Consequences

- **Positive:** Meaningful git diffs and safe partial edits; atomic saves; files editable by humans, AIs, and MCP servers with schema validation as the safety net; the format documentation doubles as the contract for a future ecosystem; no new C dependency.
- **Negative / trade-offs:** A project is a directory — sharing means a folder or user-made archive; multi-file consistency requires a manifest and careful write ordering; canonical serialization and strict validation are ongoing engineering obligations; the published JSON Schema is a public contract — breaking it requires a `formatVersion` bump and migration support.
- **Follow-ups:** The format reference and JSON Schemas are authored in `docs/reference/` with the first spec that touches persistence — this ADR fixes the approach; the reference owns the field-by-field details. That reference also defines the versioning policy (tolerant of unknown fields, strict on known fields). An official MCP server over the format is a candidate future product, out of current PRD scope.

---

## Links

- **Research:** None — the comparison lives in this ADR.
- **Related ADRs:** ADR-003 (PostgreSQL vocabulary as the ubiquitous language), ADR-004 (credentials never appear in project files — they live in the keyring), ADR-006 (pure-Rust dependency preference)
- **Docs to sync:** `docs/reference/model-files.md` format specification and JSON Schemas (seeded by reverse-engineering, completed by project-save-load).
