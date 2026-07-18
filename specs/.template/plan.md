---
title: <Feature name> — Plan
audience: [engineering, AI agents]
---

# Plan: <Feature name>

## Technical approach

<2–3 paragraphs: how the spec's behavior is realized. Name the algorithms/mechanisms and cite the ADR or external literature they come from. Pure-core logic vs adapter vs UI split per ADR-003. Deferred implementation choices get a decision procedure (measurable thresholds), not silence.>

---

## Touchpoints

Bounded contexts / modules / files to touch
- `crates/<crate>/` — <what this feature adds there; canonical crate names from the AGENTS.md crate map>
- `docs/reference/<doc>.md` — <sections authored or registered here>
- `README.md` — feature summary update

---

## Contracts to honor

- API contract: <none for desktop features, or the wire contract>
- Reference docs (schema): <which doc DEFINES each shape this feature touches; shapes are defined there, referenced here>
- Other contracts: <sibling-spec ports/services consumed; standards rules that are load-bearing; constants defined here that consumers cite>

---

## Data changes

Schema changes needed, registered against the reference docs (defined there, not here)
- <Each database/file/reference-doc change, or "None to any database or file.">

---

## Test strategy

| Layer | Test type | Proves |
|---|---|---|
| <layer> | <unit / integration (containerized PG 14–17) / QML / manual per PRD matrix> | <which acceptance criteria, by number> |
