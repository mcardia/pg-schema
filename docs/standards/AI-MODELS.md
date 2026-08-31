# AI-MODELS.md — Model selection standard for AI-assisted development

Which model executes which implementation work in pg-schema, split by active IDE track (AGENTS.md's IDE tooling roots: Claude Code and Cursor are never mixed, each owns its own dot-directory — and, as of this policy, each also owns its own model choice, since Cursor's available models are independent of Claude Code's Claude-only platform). Verify current model IDs and pricing at time of use; anything below stated as a ratio or a rationale is the decision basis, not a fixed figure to trust blindly forever.

## Cursor track

Every Cursor-spawned subagent — `sdd-executor` (task execution, every feature, with no exception for `ddl-generation`/`live-sync`/`diagram-layout`), `cascade-reviewer` (cascade stage 1), `cascade-validator` (cascade stage 2), and `docs-auditor` (SDD corpus audits) — runs on **Grok 4.6** (`cursor-grok-4.6-high-fast`), pinned in each brief's own `model:` frontmatter. This is a full replacement of the risk-tiered split the Claude Code track below still uses — an explicit operator decision, made with the trade-off understood: only one Grok variant is available (no separate effort tiers the way Claude offers `thinking-high` over a base tier), so cascade review's two stages now run the identical model under different prompts/roles rather than two different model families — the cross-model-diversity rationale the Claude Code track's own cascade row states (below) no longer applies on this track. A task that fails its red-green cycle twice (wrong approach, not a typo-level fix) escalates to the coordinating session's own judgment rather than to a different model tier, since there is no second tier to escalate to on this track. This table governs spawned task/review subagents only; the coordinating Cursor session's own interactive model is whatever the operator is running and is out of this document's scope.

## Claude Code track

Claude Code can only run Claude-family models, so it keeps the risk-tiered split below, unchanged by the Cursor-track decision above.

The principle: **split by correctness risk, not uniformly** — the SDD corpus already did the expensive reasoning (architecture, edge cases, per-task breakdown), so well-specified task execution goes to the cost-efficient tier and the existential correctness surfaces go to the stronger tier.

### Tiers

| Model | Relative cost (input/output) | Role in this project |
|---|---|---|
| Claude Sonnet 5 (`claude-sonnet-5`) | 1× (baseline) | **Default executor** for `tasks.md` items. Near-Opus coding/agentic quality; excels at literal execution of carefully specified work — exactly what the SDD corpus provides. Run core work at `xhigh` effort. |
| Claude Opus 4.8 (`claude-opus-4-8`) | ~1.7–2.5× Sonnet | **High-risk surfaces and review.** State-of-the-art long-horizon coding and bug-finding. |
| Claude Fable 5 (`claude-fable-5`) | ~3.3–5× Sonnet | **Orchestration and judgment.** Session driving, design-level decisions, unsticking the hardest debugging. Not used for routine task execution. |

### Assignment by work item

| Work | Model | Rationale |
|---|---|---|
| connection-management, i18n, reverse-engineering, project-save-load, model-editing, data-browsing, theming tasks | Sonnet 5 (`xhigh` for core-crate tasks) | Small, fully specified red-green-refactor commits |
| `ddl-generation` core tasks (diff, emitters, dependency ordering, round-trip/idempotence families) | Opus 4.8 | ADR-009 names this the riskiest correctness surface — a wrong diff is the damaged-database risk |
| `live-sync` apply semantics (transactional apply, rollback, classifiers) | Opus 4.8 | Same risk surface, executes against databases |
| `diagram-layout` engines (Sugiyama placement, A* routing, nudging) | Opus 4.8 | Algorithm-heavy, quality-metric-gated |
| cxx-qt bridge debugging when stuck | Opus 4.8 (escalate to Fable 5 if still stuck) | Long-horizon debugging strength |
| Cascade review (global methodology) | Sonnet reviews the diff → Opus validates the findings → session synthesizes | The Opus validation layer offsets Sonnet's conservative-reporting tendency in review contexts |
| Session orchestration, spec/document authoring, architectural judgment | Fable 5 | Where its capability changes outcomes |

### Standing rules

- Effort levels: `xhigh` for core-crate implementation and anything algorithmic; `high` default elsewhere; lower only for mechanical chores. `.claude/agents/` briefs carry a separate `effort:` frontmatter field (`xhigh` for `sdd-executor`, `cascade-reviewer`, and `cascade-validator`; `high` for `docs-auditor`) so spawns do not silently inherit a lower session effort. (The Cursor track above has no equivalent tiering to pin — every Cursor brief uses the identical `cursor-grok-4.6-high-fast` slug.)
- A task assigned to Sonnet 5 that fails its cycle twice (wrong approach, not a typo-level fix) escalates to Opus 4.8 rather than iterating further.
- Model choice never relaxes the process: TDD cycle, standards, and cascade review apply identically on every tier, and identically across both tracks.

## Standing rule (both tracks)

Re-evaluate this table when a new model generation ships or pricing changes materially.
