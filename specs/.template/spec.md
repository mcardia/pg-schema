---
title: <Feature name>
audience: [engineering, AI agents]
owner: Mario
---

# Spec: <Feature name>

## Summary

<2–4 sentences: what the user can do when this feature exists. Behavior, not implementation.>

---

## Actors and scope

Actors
- <Who interacts with this feature>

In scope
- <Capability bullet — each one traceable to an acceptance criterion below>

Non-goals
- <Explicitly excluded concerns, each with its owner: "(owned by specs/<other>/)" or "(excluded by ADR-0xx)">

---

## Acceptance criteria

<Given/When/Then bullets. Every criterion must be verifiable by a test in plan.md's test-strategy table — or explicitly marked:>
- (Cross-feature, verified once <feature> lands) <criterion whose verification depends on a later feature; state what THIS feature builds vs what the later one verifies.>

---

## Functional requirements

### <Requirement name>
<Behavior in prose. Cite reference docs for shapes ("registered in docs/reference/<doc>.md, not defined here") and ADRs for decisions.>

**Exceptions**
- <Each failure/edge path and its behavior; "None" if truly none, with the reason.>

---

## Backing decisions and standards

- ADRs: <ADR-0xx — why it backs this feature; the central authority first. An unbacked decision is a stop condition — author the ADR first.>
- Sibling specs: <specs/<other>/ — the contract consumed or provided.>
- Standards: <docs/standards/*.md relevant here; name the central rule if one standard is load-bearing.>

---

## Open questions

- <Genuinely open items only — with who resolves them and when. "None" is the goal before plan.md is authored.>
