---
title: Theming — Tasks
audience: [engineering, AI agents]
---

# Tasks: Theming

Execute in order. Each task is one commit / one red-green-refactor cycle.

- [ ] 1. UI: theme controller — effective-scheme resolution logic (override wins; system follows; unknown → light) as testable plain logic
- [ ] 2. Config adapter: override persistence (own file in the app-level config area, corrupt/missing → system fallback)
- [ ] 3. UI: bridge QObject — colorScheme signal subscription, effective-scheme and override properties, live-switch and suppression behavior
- [ ] 4. UI: QML theme singleton — semantic color roles with dark and light value sets; contrast checks for diagram roles
- [ ] 5. UI: Qt Quick Controls style/palette wiring from the singleton; dialogs and data grid consume roles
- [ ] 6. UI: diagram canvas theming — nodes, connectors, selection, warning accents from theme roles
- [ ] 7. UI: settings dialog with the system/dark/light control, applied immediately and persisted
- [ ] 8. App: startup wiring — load override, initialize controller before first window; no-literal-colors lint gate + README feature-summary update
