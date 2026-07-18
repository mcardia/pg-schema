---
title: Internationalization (i18n) — Plan
audience: [engineering, AI agents]
---

# Plan: Internationalization (i18n)

## Technical approach

An `i18n` module in `crates/ui` wraps `fluent-rs` (ADR-012). A **catalog registry** discovers catalogs at startup — shipped `.ftl` files from application resources plus drop-ins from the XDG user catalog directory — validates each (reporting file/position/reason for malformed ones, excluding them), and registers languages by identifier with drop-ins overriding shipped catalogs. A **language selector** combines the persisted override ("system" or a specific language) with the detected system locale (Qt's `QLocale::system`, which reflects the KDE/GNOME setting) and resolves to the closest registered catalog, defaulting to English on no match, stale override, or undetectable locale. The **resolver** holds the active FluentBundle plus the English baseline: lookups try active-then-English, report each fallback/missing key once per session, render the raw key only when a key is missing everywhere, and never panic on interpolation errors (English text + report).

QML consumes one **bridge singleton** (per CXX-QT.md): a QObject exposing `tr(key)` / `tr(key, args)` invokables and a `revision` property; every QML text binding references `revision` so bumping it on a language change re-evaluates all visible text — the standard live-retranslate pattern, no restart. The core stays text-free (ADR-003): domain errors are typed codes with parameters; a UI-side **error mapper** turns each code into a message key, covered by the same completeness gate. That **completeness gate** is a test that extracts every key referenced in QML and Rust UI code and asserts each exists in the English catalog — a missing key fails CI. The settings dialog is **created by this feature** (i18n executes before theming, which later adds its three-state control to the same dialog) and gains a language picker listing "system" plus each catalog's self-declared name, persisted through the app-level config adapter. Tasks also author `docs/reference/translations.md` (catalog locations, key naming convention, fallback policy, drop-in contract) and ship the English baseline plus one complete additional language (pt-BR) as the reference implementation.

---

## Touchpoints

Bounded contexts / modules / files to touch
- `crates/ui/` — `i18n` module: catalog registry (discovery, validation, drop-in override), language selector (locale detection + override resolution), resolver (fallback chain, once-per-session reporting), bridge singleton (`tr` invokables + `revision`), error-code → message-key mapper, settings language picker; migration of pre-existing surfaces (the connection-management UI) to catalog keys
- `crates/adapter-config/` — language-override persistence (own key/file in the app-level config area, corrupt-value fallback to "system")
- `crates/app/` — startup wiring: load override, initialize the registry and selector before the first window
- Application resources — shipped catalogs: `en` (baseline) and `pt-BR` (reference translation)
- `docs/reference/translations.md` — new reference doc authored by this feature (catalog locations, key convention, fallback policy, drop-in contract)
- `README.md` — feature summary update

---

## Contracts to honor

- API contract: none — desktop feature, no wire API (the catalog format contract is Fluent's published spec plus our reference doc).
- Reference docs (schema): `docs/reference/translations.md` — authored here; owns catalog location, key naming, and fallback policy; `docs/reference/model-files.md` untouched (no UI text in project files).
- Other contracts: app-level config mechanism (connection-management owner; theming precedent); QT-QML.md no-hard-coded-text rule (every feature's QML honors it); core-emits-codes-not-text boundary (ADR-003) honored by all features' error paths.

---

## Data changes

Schema changes needed, registered against the reference docs (defined there, not here)
- None to any database or model file.
- New reference doc `docs/reference/translations.md` authored by this feature's tasks; the language-override section registers in `docs/reference/app-config.md` (authored by connection-management) alongside the theming override.

---

## Test strategy

| Layer | Test type | Proves |
|---|---|---|
| `ui` catalog registry | Unit tests: discovery from both sources, validation with file/position reporting, malformed exclusion, drop-in override notice | Criteria 6, 7 |
| `ui` language selector | Unit tests: locale→catalog resolution (exact, closest, none→English), override precedence, stale-override fallback, undetectable locale | Criteria 1, 2, 3, 4 |
| `ui` resolver | Unit tests: fallback chain order, once-per-session reporting, raw-key last resort, interpolation-error safety, Fluent plural/interpolation rendering per language | Criteria 5, 10 |
| `ui` bridge | Tests: `tr` lookups, revision bump on language change re-resolves, settings change and system change both trigger | Criteria 3, 4 |
| Completeness gate | Automated test: every key referenced in QML/Rust UI code (including error-mapper keys) exists in the English catalog; fails CI otherwise | Criteria 8 (mechanized side), 9 |
| Error mapper | Unit tests: every core error code maps to a key; unmapped code renders generic message with visible code | Core-error requirement |
| Config adapter | Unit tests: override persistence round-trip, corrupt value → "system" | Criterion 3 (persistence) |
| QML smoke | Language picker lists system + catalogs; live switch re-renders visible text; no literal user-facing strings (lint per QT-QML.md) | Criteria 3, 7, 8 |
| Manual validation | KDE and GNOME: system-locale start, live system-locale change, pt-BR full walkthrough | Criteria 1, 4 |
