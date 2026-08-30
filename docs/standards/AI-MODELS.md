# AI-MODELS.md — Model selection standard for AI-assisted development

Which Claude model executes which implementation work in pg-schema. The principle: **split by correctness risk, not uniformly** — the SDD corpus already did the expensive reasoning (architecture, edge cases, per-task breakdown), so well-specified task execution goes to the cost-efficient tier and the existential correctness surfaces go to the stronger tier. Verify current model IDs and pricing at time of use; the ratios below are the decision basis, not the exact figures.

## Tiers

| Model | Relative cost (input/output) | Role in this project |
|---|---|---|
| Claude Sonnet 5 (`claude-sonnet-5`) | 1× (baseline) | **Default executor** for `tasks.md` items. Near-Opus coding/agentic quality; excels at literal execution of carefully specified work — exactly what the SDD corpus provides. Run core work at `xhigh` effort. |
| Claude Opus 4.8 (`claude-opus-4-8`) | ~1.7–2.5× Sonnet | **High-risk surfaces and review.** State-of-the-art long-horizon coding and bug-finding. |
| Claude Fable 5 (`claude-fable-5`) | ~3.3–5× Sonnet | **Orchestration and judgment.** Session driving, design-level decisions, unsticking the hardest debugging. Not used for routine task execution. |

## Assignment by work item

| Work | Model | Rationale |
|---|---|---|
| connection-management, i18n, reverse-engineering, project-save-load, model-editing, data-browsing, theming tasks | Sonnet 5 (`xhigh` for core-crate tasks) | Small, fully specified red-green-refactor commits |
| `ddl-generation` core tasks (diff, emitters, dependency ordering, round-trip/idempotence families) | Opus 4.8 | ADR-009 names this the riskiest correctness surface — a wrong diff is the damaged-database risk |
| `live-sync` apply semantics (transactional apply, rollback, classifiers) | Opus 4.8 | Same risk surface, executes against databases |
| `diagram-layout` engines (Sugiyama placement, A* routing, nudging) | Opus 4.8 | Algorithm-heavy, quality-metric-gated |
| cxx-qt bridge debugging when stuck | Opus 4.8 (escalate to Fable 5 if still stuck) | Long-horizon debugging strength |
| Cascade review (global methodology) | Sonnet reviews the diff → Opus validates the findings → session synthesizes | Unchanged from the global operating rules; the Opus validation layer offsets Sonnet's conservative-reporting tendency in review contexts |
| Session orchestration, spec/document authoring, architectural judgment | Fable 5 | Where its capability changes outcomes |

## Standing rules

- Effort levels: `xhigh` for core-crate implementation and anything algorithmic; `high` default elsewhere; lower only for mechanical chores. The project agent definitions (`.claude/agents/` in Claude Code, `.cursor/agents/` in Cursor — see AGENTS.md IDE tooling roots; never mix) pin these so spawns do not silently inherit a lower session effort: Claude Code's briefs carry a separate `effort:` frontmatter field (`xhigh` for `sdd-executor`, `cascade-reviewer`, and `cascade-validator`; `high` for `docs-auditor`); Cursor has no separate effort field — its briefs bake the tier into the `model:` slug itself (e.g. `claude-sonnet-5-thinking-high`, `claude-opus-5-thinking-high`).
- A task assigned to Sonnet 5 that fails its cycle twice (wrong approach, not a typo-level fix) escalates to Opus 4.8 rather than iterating further.
- Model choice never relaxes the process: TDD cycle, standards, and cascade review apply identically on every tier.
- Re-evaluate this table when a new model generation ships or pricing changes materially.
