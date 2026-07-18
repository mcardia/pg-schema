---
title: Internationalization (i18n)
audience: [engineering, AI agents]
owner: Mario
---

# Spec: Internationalization (i18n)

## Summary

Every user-visible interface text renders from a key defined in a per-language catalog file (ADR-012 Fluent catalogs); the interface language defaults to the KDE/GNOME system locale, is overridable by the user in settings with a live switch, and falls back down a defined chain ending at English.

---

## Actors and scope

Actors
- User on a KDE or GNOME desktop
- Translation contributors (humans, AIs) editing or adding catalog files — a supported input per ADR-012

In scope
- Catalog discovery and loading: shipped catalogs plus drop-in catalogs from a user directory, validated on load
- Language selection: system-locale default, user override (system / specific language) persisted in the app-level config area
- Live language switching without restart
- Resolution with a fallback chain (active language → English), with every fallback and missing key reported
- Stable key convention and the English catalog as the complete baseline, enforced by a completeness gate
- Mapping of core error codes to message keys (the domain core stays free of user-visible text)
- Settings UI: language picker listing every available catalog plus "system"
- Authoring of the translations reference doc in `docs/reference/` (catalog location, key rules, fallback policy)

Non-goals
- Translating generated DDL, SQL, log output, or file formats (logs and scripts stay English; ADR-007 vocabulary untouched)
- Locale-aware formatting of user data values in the data grid (values render as PostgreSQL returns them)
- Right-to-left layout mirroring (future work; catalog mechanism does not block it)
- Translating documentation or in-repo docs
- Building a translation-management web service or editor

---

## Acceptance criteria

- Given a system locale with a matching catalog (e.g., pt-BR), when the app starts, then the entire UI renders in that language.
- Given a system locale with no matching catalog, when the app starts, then the UI renders in English and the manual override remains available.
- Given the user selects a specific language in settings, then the UI switches live (no restart), and the choice persists across restarts.
- Given the user switches the override back to "system", then the UI immediately follows the current system locale again.
- Given a key missing from the active language's catalog, then the English text renders in its place — never a blank, never a raw key — and the fallback is reported once per key.
- Given a malformed catalog file, when catalogs load, then the problem is reported with file and position, and the app stays fully usable through the fallback chain.
- Given a new valid catalog file dropped into the user catalog directory, then its language appears in the settings picker without rebuild or reinstall.
- Given any UI surface, then every user-visible string comes from a catalog key through the translation bridge — a literal user-facing string in QML is a standards violation (QT-QML.md), caught by review/lint.
- Given the English baseline catalog, then every key referenced anywhere in the codebase exists in it — enforced by an automated completeness gate that fails the build otherwise.
- Given messages with interpolation or plurals, then they render correctly per the active language's rules as defined in its own catalog (Fluent semantics).

---

## Functional requirements

### Catalog discovery and loading
On start, the app loads shipped catalogs from its resources and scans the user catalog directory for drop-ins; each catalog is validated on load and registered by its language identifier.

**Exceptions**
- A malformed catalog is reported (file, position, reason) and excluded; the app continues with the remaining catalogs.
- A drop-in catalog for an already-shipped language overrides it — reported as a notice.

### Language selection
The effective language derives from the persisted override: "system" (default) resolves the KDE/GNOME locale to the closest available catalog; a specific language selects it directly; no match resolves to English.

**Exceptions**
- Undetectable system locale: English, staying in system mode.
- A persisted override for a catalog that no longer exists: fall back to system behavior with a notice.

### Live switching
Changing the effective language re-resolves all visible text immediately — no restart; the settings change and the system-locale change (while in system mode) both trigger it.

**Exceptions**
- None — live switching is unconditional.

### Resolution and fallback
Every lookup resolves in the active language first, then falls down the chain to English; missing keys and fallbacks are reported once per key per session; a key missing everywhere renders the key itself as a last resort and is reported as a defect.

**Exceptions**
- Interpolation errors (wrong or missing arguments) render the English message and are reported — never a crash.

### Key convention and completeness
Keys are stable, hierarchical identifiers (per the translations reference doc); English is the complete baseline: an automated gate verifies every referenced key exists in the English catalog.

**Exceptions**
- None — a referenced key absent from English fails the gate.

### Core error mapping
The domain core emits typed error codes with parameters, never user-visible text; the UI maps each code to a message key. The completeness gate covers these keys too.

**Exceptions**
- An unmapped error code renders a generic error message with the code visible, reported as a defect.

### Settings language picker
Settings offer "system" plus every registered catalog, shown by its self-declared language name; selection applies immediately and persists via the app-level config area.

**Exceptions**
- A corrupt or missing persisted value falls back to "system" silently.

---

## Backing decisions and standards

- ADRs: ADR-012 — key-based Fluent catalogs resolved in Rust (central authority: mechanism, fallback, drop-in languages); ADR-005 / ADR-002 — QML consumes translations through a cxx-qt bridge singleton; ADR-003 — hexagonal architecture (translation resolution behind a port; core emits error codes, never text); ADR-007 — precedent for plain-text, documented, externally editable files.
- Sibling specs: specs/theming/ — same settings dialog and app-level config persistence pattern (separate value); specs/connection-management/ — app-level config mechanism owner; all feature specs — their UI surfaces render text via this feature's keys (QT-QML.md rule).
- Standards: docs/standards/QT-QML.md (no hard-coded user-visible text — central rule); docs/standards/RUST.md; docs/standards/CXX-QT.md; docs/standards/TESTING.md; docs/standards/logging-errors.md once authored (logs stay English).

---

## Open questions

- None — catalog file layout and key naming live in the translations reference doc authored by this feature's tasks.
