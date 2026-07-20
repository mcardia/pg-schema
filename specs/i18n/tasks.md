---
title: Internationalization (i18n) — Tasks
audience: [engineering, AI agents]
---

# Tasks: Internationalization (i18n)

Execute in order. Each task is one commit / one red-green-refactor cycle.

- [x] 1. Docs: author `docs/reference/translations.md` — catalog locations (shipped + XDG drop-in), key naming convention, fallback policy, drop-in contract
- [x] 2. UI `i18n`: catalog registry — discovery from resources and user directory, Fluent validation with file/position reporting, malformed exclusion, drop-in override notice
- [x] 3. UI `i18n`: language selector — system-locale detection, override precedence (system / specific), closest-catalog resolution, English default, stale-override fallback
- [x] 4. UI `i18n`: resolver — active→English fallback chain, once-per-session missing-key reporting, raw-key last resort, interpolation-error safety
- [x] 5. UI `i18n`: completeness gate — extract referenced keys from QML and Rust UI code, assert presence in the English catalog, wire as failing test
- [x] 6. UI: bridge singleton — `tr(key)` / `tr(key, args)` invokables, `revision` property, live re-resolution on language change
- [x] 7. Config adapter: language-override persistence (own value, corrupt → "system")
- [x] 8. UI: error-code → message-key mapper for core errors; unmapped-code generic path; gate coverage
- [x] 9. UI: settings language picker — "system" + self-declared catalog names, immediate apply, persistence
- [x] 10. UI: migrate pre-existing surfaces (the connection-management dialogs, forms, and messages from position 1) to catalog keys; completeness gate green over the whole codebase
- [ ] 11. Resources: English baseline catalog + complete pt-BR reference catalog; wire the `crates/app` `QEvent::LocaleChange` event filter to the bridge's `refreshSystemLocale()` (closes spec.md's exception-free live-switching FR), validated by the KDE/GNOME live system-locale-change manual walkthrough (plan.md's manual-validation row); QML smoke tests (live switch, picker, no-literal-strings lint) + README feature-summary update
