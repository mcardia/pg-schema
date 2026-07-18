# Verification standard — audits of the SDD corpus and agent work

How pg-schema verifies large bodies of documentation (and, later, agent-produced work in general). This codifies the audit pattern that took the corpus to READY, so any session can repeat it without rediscovering it.

## Principles

1. **Verify at source, never trust the report.** An auditor's finding is a claim; the coordinating session confirms or refutes it by reading/grepping the actual files before acting. A claim that cannot be evidenced with `file:line` is not a finding.
2. **Independent agents, no shared context.** Audit agents are spawned fresh, never seeded with the session's beliefs about the corpus — only with the corpus itself and the checklist.
3. **Different lenses beat more of the same lens.** Pair at minimum a **consistency** lens (do documents contradict each other: names, orders, ownership, cross-references?) and a **completeness** lens (is anything mandated but owned by no document/task?). Add lenses when the surface warrants (security, test-coverage, terminology).
4. **Findings become an executable fix plan, not ad-hoc edits.** Validated findings are consolidated into `plans/plan-readiness-fixes-<scope>.md`-style documents: evidence first, then ordered steps, one commit per step.
5. **Fresh eyes re-verify.** After the fix plan executes, a re-verification agent (fresh, or the original resumed with only the fix list) checks every fix at source and scans for regressions the fixes introduced. Only its READY verdict closes the cycle.
6. **Mechanize what repeats.** Any finding class that recurs (stale markers, name drift, dead references) graduates from audit checklists into `scripts/check-docs.sh`, so agents stop paying for it.

## When to trigger a full audit

- Before declaring any large documentation body READY (corpus, a multi-spec wave, a standards overhaul).
- After autonomous batch authoring (multiple documents written without per-stage operator review) — batch authoring is the known drift generator.
- On operator order.

Single-document changes do not need an audit; they need the docs lint (`scripts/check-docs.sh`) and the amendment protocol (AGENTS.md).

## The cycle

1. **Audit** — spawn N ≥ 2 impartial agents (one per lens). Brief: scope, the authority model (AGENTS.md), the demand for `file:line` evidence, and a NOT READY / READY verdict. Agents do not fix anything.
2. **Cross-verify** — the coordinating session checks every finding at source; classifies each as accepted (with severity: blocker / major / minor) or rejected (with reason). Rejections are recorded — they prevent re-flagging.
3. **Plan** — accepted findings become an ordered fix plan (documentation-only steps where possible), committed before execution.
4. **Execute** — per-step, one commit each, under the normal approval rules.
5. **Re-verify** — fresh verification pass per principle 5. Defects found here loop back to step 3.
6. **Declare** — READY is declared only by the re-verification verdict, never by the session that made the fixes.

## Verdict format

Auditors and verifiers end with: `READY` or `NOT READY`, then a numbered defect list — one line of claim, then `file:line` evidence. Terse prose; evidence over opinion.

## Relation to other review mechanisms

- **Cascade 3-stage review** (global operating instructions) covers production code merging to main — a different instrument; this standard covers documentation bodies and agent-output verification.
- **Docs lint** (`scripts/check-docs.sh`, gate in `docs/standards/CI.md`) is the mechanized, always-on subset of the audit; audits look for what the lint cannot see (semantic contradictions, unowned mandates, wrong attributions).
