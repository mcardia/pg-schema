---
name: adr
description: "Author or amend one pg-schema Architecture Decision Record with context, alternatives, decision, and trade-offs. Use only when explicitly invoked."
---

# pg-schema architecture decisions

Adapted from the Cursor copy of the mcardia-claude-kit ADR generator. Invoke with `$adr` and the proposed decision. Read `AGENTS.md`, the PRD, relevant existing ADRs, and affected specs, standards, reference docs, and diagrams before drafting. The PRD owns intent; ADRs own architectural choices; specs own feature design; reference docs own data shapes.

One ADR owns one decision. Check that an existing ADR does not already settle it. If several decisions arise, separate them. Use the next available ADR identifier and the repository's existing filename convention.

## Gather and draft

Pre-fill facts from the corpus. Ask only genuinely ambiguous questions, then present a concrete draft for approval instead of confirming each interview stage. Capture:

- Context and decision drivers.
- At least two real options with pros and cons; compare platform fit, adoption, and future constraints when useful.
- One chosen option and rationale tied to the drivers.
- Positive consequences, accepted trade-offs, and necessary follow-ups.
- Supporting research where needed, related ADRs, affected documents, and status.

Use available research tools when evidence is needed; do not require an unavailable research skill. Keep research detail in its own source and cite it. Do not restate feature plans or define schemas inside an ADR.

Default to Proposed until operator acceptance. Obtain approval before writing under `AGENTS.md` and the live authorization scope. All output is English and Markdown; never offer or produce JSON document exports. Bodies contain no dates or change history.

## Output template

Generate the ADR exclusively following this template:

```markdown
---
title: "ADR-[NNN] — [decision title]"
status: [Proposed|Accepted|Superseded by ADR-XXX]
---

# ADR-[NNN] — [decision title]

## Context

[the forces, problem, and constraints that require a decision]

---

## Decision drivers

- [driver 1]
- [driver 2]

---

## Considered options

### [Option A]
- **Most Native:** [note]
- **Most Used:** [note]
- **Future-Proof:** [note]
- **Pros:** [list]
- **Cons:** [list]

### [Option B]
- **Most Native:** [note]
- **Most Used:** [note]
- **Future-Proof:** [note]
- **Pros:** [list]
- **Cons:** [list]

---

## Decision

[the chosen option, stated plainly]

**Rationale:** [why it wins against the drivers]

---

## Consequences

- **Positive:** [outcomes gained]
- **Negative / trade-offs:** [costs accepted]
- **Follow-ups:** [migration path, exit path, things to revisit]

---

## Links

- **Research:** [research that backs the comparison, if any]
- **Related ADRs:** [ADR-XXX]
- **Docs to sync:** [standards / reference docs that must follow this decision]
```

## Completion checks

Confirm the title expresses one decision, at least two options have pros and cons, rationale follows the drivers, and consequences include an accepted trade-off. Verify cited paths and architectural consistency.

Follow the amendment protocol in `AGENTS.md`: synchronize affected diagrams and moved traceability mappings, keep the constitution current (including the ADR range when needed), and run `scripts/check-docs.sh --full`. Report the draft or authored path, approval status, unresolved questions, and verification results.
