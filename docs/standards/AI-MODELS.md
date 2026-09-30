# AI-MODELS.md — Model selection standard for AI-assisted development

Model selection is scoped to the active tooling track in `AGENTS.md`. Claude Code, Cursor, and Codex retain separate configurations. Verify model availability before changing a pinned model; historical pricing ratios in the track-specific rationale are not current price quotes.

## Codex track

The coordinating session uses the operator-selected model and reasoning effort. The four custom agents in `.codex/agents/` omit `model` and `model_reasoning_effort`, inheriting the coordinating session settings unless the operator explicitly supplies a subagent override. Do not copy Cursor or Claude model identifiers into Codex configuration. Keep global Codex subagent defaults unset when parent inheritance is intended; an operator-configured global default or explicit spawn override takes precedence over parent settings.

The roles remain `sdd-executor`, `cascade-reviewer`, `cascade-validator`, and `docs-auditor`. Reviewer, validator, and auditor definitions request a read-only sandbox and prohibit mutations in their instructions; execution inherits the session permissions. A role never expands the operator's authorized task scope.

The cascade retains independent stages: a fresh reviewer sees the diff and owning spec/plan/task; a fresh validator sees the findings and checks them against repository evidence; the coordinator synthesizes the result. Inherited models do not guarantee model-family diversity; independence comes from fresh context and different role inputs. If custom-role selection is unavailable in the host, pass the Codex role's instructions to the native generic spawn tool and retain these context and permission constraints.

A task that fails its red-green cycle twice because of an incorrect approach escalates to the coordinator's judgment. Do not silently switch providers or models. TDD, verification gates, and the cascade apply to every implementation task, including DDL, live-sync, and layout engines. A genuine spec or architecture gap still requires an operator ruling.

Configuration conventions: [Codex custom agents](https://developers.openai.com/codex/subagents) and [project configuration](https://developers.openai.com/codex/config-basic).

## Cursor track

Every Cursor-spawned subagent — `sdd-executor` (task execution, every feature, with no exception for `ddl-generation`/`live-sync`/`diagram-layout`), `cascade-reviewer` (cascade stage 1), `cascade-validator` (cascade stage 2), and `docs-auditor` (SDD corpus audits) — runs on **Grok 4.6** (`cursor-grok-4.6-high-fast`), pinned in each brief's own `model:` frontmatter. This is a full replacement of the risk-tiered split the Claude Code track below still uses — an explicit operator decision, made with the trade-off understood: only one Grok variant is available (no separate effort tiers the way Claude offers `thinking-high` over a base tier), so cascade review's two stages now run the identical model under different prompts/roles rather than two different model families — the cross-model-diversity rationale the Claude Code track's own cascade row states (below) no longer applies on this track. A task that fails its red-green cycle twice (wrong approach, not a typo-level fix) escalates to the coordinating session's own judgment rather than to a different model tier, since there is no second tier to escalate to on this track. This table governs spawned task/review subagents only; the coordinating Cursor session's own interactive model is whatever the operator is running and is out of this document's scope.

## Claude Code track

Claude Code can only run Claude-family models, so it keeps the risk-tiered split below, unchanged by the Cursor-track decision above.

The principle: **split by correctness risk, not uniformly** — the SDD corpus already did the expensive reasoning (architecture, edge cases, per-task breakdown), so well-specified task execution goes to the cost-efficient tier and the existential correctness surfaces go to the stronger tier.

### Tiers

| Model | Relative cost (input/output) | Role in this project |
|---|---|---|
| Claude Sonnet 5.5 (`claude-sonnet-5-5`) | 1× (baseline) | **Default agent model**: `sdd-executor` and `cascade-reviewer`, pinned at `high` effort. Excels at literal execution of carefully specified work — exactly what the SDD corpus provides. |
| Claude Opus 5.5 (`claude-opus-5-5`) | ~1.7–2.5× Sonnet | **Verifiers**: `cascade-validator` and `docs-auditor`, pinned at `medium` effort. |
| Claude Opus 4.8 (`claude-opus-4-8`) | ~1.7–2.5× Sonnet | **High-risk surfaces.** State-of-the-art long-horizon coding and bug-finding. |
| Claude Fable 5 (`claude-fable-5`) | ~3.3–5× Sonnet | **Orchestration and judgment.** Session driving, design-level decisions, unsticking the hardest debugging. Not used for routine task execution. |

### Assignment by work item

| Work | Model | Rationale |
|---|---|---|
| connection-management, i18n, reverse-engineering, project-save-load, model-editing, data-browsing, theming tasks | Sonnet 5.5 (`high`) | Small, fully specified red-green-refactor commits |
| `ddl-generation` core tasks (diff, emitters, dependency ordering, round-trip/idempotence families) | Opus 4.8 | ADR-009 names this the riskiest correctness surface — a wrong diff is the damaged-database risk |
| `live-sync` apply semantics (transactional apply, rollback, classifiers) | Opus 4.8 | Same risk surface, executes against databases |
| `diagram-layout` engines (Sugiyama placement, A* routing, nudging) | Opus 4.8 | Algorithm-heavy, quality-metric-gated |
| cxx-qt bridge debugging when stuck | Opus 4.8 (escalate to Fable 5 if still stuck) | Long-horizon debugging strength |
| Cascade review (global methodology) | Sonnet 5.5 (`high`) reviews the diff → Opus 5.5 (`medium`) validates the findings → session synthesizes | The Opus validation layer offsets Sonnet's conservative-reporting tendency in review contexts |
| Session orchestration, spec/document authoring, architectural judgment | Fable 5 | Where its capability changes outcomes |

### Standing rules

- Effort levels: `high` for agents (`sdd-executor`, `cascade-reviewer`); `medium` for verifiers (`cascade-validator`, `docs-auditor`). `.claude/agents/` briefs carry `model:` and `effort:` frontmatter fields with these values so spawns do not silently inherit the session's model or effort; briefs never restate them. (The Cursor track above has no equivalent tiering to pin — every Cursor brief uses the identical `cursor-grok-4.6-high-fast` slug.)
- A task assigned to Sonnet 5.5 that fails its cycle twice (wrong approach, not a typo-level fix) escalates to Opus 4.8 rather than iterating further.
- Model choice never relaxes the process: TDD cycle, standards, and cascade review apply identically on every tier, and identically across both tracks.

## Standing rule (all tracks)

Re-evaluate this table when a new model generation ships or pricing changes materially.
