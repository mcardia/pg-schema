---
title: <Feature name> — Tasks
audience: [engineering, AI agents]
---

# Tasks: <Feature name>

Execute in order. Each task is one commit / one red-green-refactor cycle.

- [ ] 1. <One TDD cycle: scope small enough for a single red-green-refactor. Name the crate (`core`/`adapter-pg`/…), the artifact, and the tests. Doc-authoring tasks name the exact file and sections.>
- [ ] 2. <…>

<Ordering rules: reference docs and pure-core logic before adapters; adapters before UI; app wiring and end-to-end smoke near the end; `README.md` feature summary update last. Cross-feature integration points state which sibling task consumes them.>
