---
name: spec
description: "Author or amend a pg-schema feature spec, plan, and tasks in SDD order. Use only when the operator explicitly invokes this skill."
---

# pg-schema feature specifications

Adapted from the Cursor copy of the mcardia-claude-kit spec generator. Invoke with `$spec` and the feature name or amendment request. Follow `AGENTS.md` and the live authorization scope.

## Context before questions

Read `AGENTS.md`, `docs/prd.md`, relevant ADRs under `docs/adr/`, `docs/traceability.md`, applicable standards and reference docs, sibling specs, and affected C4/Mermaid diagrams. Start from the actual house templates in `specs/.template/`; for amendments, also read all three existing feature files.

Present a short context map explaining which sources own intent, decisions, shapes, contracts, and verification. Pre-fill what those sources already settle. Ask only genuinely ambiguous questions and present drafts for approval; do not require a confirmation after every interview topic.

## Authoring order

1. Draft `specs/<feature>/spec.md`: WHAT, actors, scope, observable acceptance criteria, functional requirements with explicit exception behavior, backing decisions, and unresolved questions.
2. Obtain approval for the spec before writing it or drafting the plan, unless the live authorization explicitly covers the relevant action. Resolve architectural gaps through an operator-approved ADR before proceeding; a spec cannot invent architecture.
3. Draft `plan.md`: technical approach, canonical crate touchpoints, consumed contracts, changes registered against reference-doc owners, and a test-strategy table covering every criterion. Do not redefine data shapes in the plan.
4. Obtain approval for the plan before writing it or drafting tasks under the same authorization rules.
5. Draft `tasks.md`: ordered units, each exactly one commit and one red-green-refactor cycle. Reference docs and pure-core logic precede adapters, UI, wiring, and end-to-end verification. State cross-feature handoffs explicitly; finish with the feature-summary update.
6. Obtain approval for the tasks before writing them under the same authorization rules. Authoring a task list does not authorize executing it.

Use `specs/.template/spec.md`, `specs/.template/plan.md`, and `specs/.template/tasks.md` as the output formats. Preserve cross-feature verification markers, exception blocks, and named ownership of non-goals. Keep bodies atemporal and all output in English. Produce Markdown only; never offer or generate JSON document exports.

## Amendment completion

For an amendment, follow `AGENTS.md`'s amendment protocol in the same stage: run `scripts/check-docs.sh --full`; synchronize affected C4/Mermaid diagrams for behavior or structure changes; update `docs/traceability.md` if a mapping moves; keep `AGENTS.md` current. Never execute the newly authored implementation tasks during documentation work.

Report authored or drafted paths, unresolved decisions, approval state, and verification results. Claim a completed stage only when the required approvals and checks are satisfied.
