---
title: "ADR-012 — UI internationalization: key-based Fluent catalogs resolved in Rust"
status: Accepted
---

# ADR-012 — UI internationalization: key-based Fluent catalogs resolved in Rust

## Context

FR-010 requires a multi-language interface: every user-visible string must come from a variable (key) defined in a language file — never hard-coded in QML or Rust — with the language defaulting to the KDE/GNOME system locale and overridable by the user. The operator fixed the file-based requirement: interface text lives in catalog files, one per language, so adding a language means adding a file. The project's precedent (ADR-007) strongly favors plain-text, documented, AI-editable formats — third parties, including AIs, should be able to author or fix a translation by editing a file. The UI is QML (ADR-005) over cxx-qt (ADR-002), with a pure-Rust dependency preference (ADR-006).

---

## Decision drivers

- Every UI string referenced by key; source text itself lives in a catalog file (operator requirement — rules out source-string-in-code approaches)
- Plain-text, human- and AI-editable catalogs (ADR-007 precedent)
- Correct i18n semantics: plurals, interpolation, per-language grammar — not naive string substitution
- Pure-Rust implementation preferred; no C dependencies (ADR-006 precedent); OSS-only tooling
- Live language switching without restart; system-locale default with user override
- Community extensibility: a new language must be a dropped-in file, no rebuild

---

## Considered options

### A. Qt Linguist toolchain (`qsTr()` + `.ts`/`.qm` + QTranslator)
- **Most Native:** The Qt-standard path; first-class QML integration and live retranslate support.
- **Most Used:** Dominant across Qt applications for two decades; mature tooling (lupdate/lrelease/Linguist).
- **Future-Proof:** Stable, but bound to source-string keying and a compile step.
- **Pros:** Zero bridge work — `qsTr()` everywhere; Qt handles locale plurals; established translator workflow.
- **Cons:** Source text lives inline in QML/C++ code, not in a catalog of keys — directly violating the operator requirement; `.ts` is XML and `.qm` is a compiled binary, both hostile to direct human/AI editing; translations key off source strings, so editing a label silently orphans its translations; adding a language requires the lrelease build step.

### B. Fluent catalogs (`.ftl`) resolved in Rust via `fluent-rs`, exposed to QML through the bridge
- **Most Native:** Not Qt-native, but native to the project's own stack — pure Rust (Mozilla's `fluent-rs`, Apache-2.0/MIT), no C dependency.
- **Most Used:** The modern localization system of the Mozilla ecosystem with growing Rust adoption; Fluent's syntax is a published specification.
- **Future-Proof:** Designed for asymmetric localization — plurals, selectors, interpolation handled per language in the catalog itself; plain-text `.ftl` files any tool or AI can edit; no build step, catalogs load at runtime.
- **Pros:** Matches the operator requirement literally — every string is a key in a per-language catalog file; AI/human-editable plain text with stable keys (editing English text never orphans other languages); live switching is a catalog reload plus a QML notify; dropped-in `.ftl` file adds a language.
- **Cons:** Qt Linguist tooling is unused; a small resolution layer must be built (lookup QObject on the bridge, missing-key fallback and reporting); QML strings go through a lookup call instead of `qsTr()`.

### C. gettext (`.po`) via `gettext-rs`
- **Most Native:** The GNU/GNOME standard; familiar to Linux translators.
- **Most Used:** The largest translation-community mindshare on Linux.
- **Future-Proof:** Extremely stable but architecturally dated (source-string keying, C library).
- **Pros:** Huge translator tooling ecosystem (Poedit, Weblate); well-understood plural rules.
- **Cons:** `gettext-rs` binds the C libintl — against the pure-Rust preference; keys off source strings like option A; message syntax weaker than Fluent for grammar-heavy languages; compile step (`.mo`).

---

## Decision

pg-schema uses **key-based Fluent catalogs resolved in Rust** (option B): one `.ftl` file per language shipped with the app, stable message keys referenced by all UI code, resolution through `fluent-rs` behind a translation port, exposed to QML as a bridge object with live-switch notification. The default language follows the system locale (KDE/GNOME); the user can override it in settings; unresolved keys fall back down a language chain ending at English, and every fallback is reported.

**Rationale:** The operator requirement — text as variables in a file — eliminates the source-string approaches (A and C) by construction. Between file-based candidates, Fluent wins on every remaining driver: pure Rust with no C dependency, plain-text catalogs that humans and AIs edit directly (the ADR-007 ethos), correct plural/interpolation semantics defined per language inside the catalog, and runtime loading that makes both live switching and community language drops trivial.

---

## Consequences

- **Positive:** Every UI string is auditable in one place per language; stable keys decouple English copy edits from other languages; translations are contributable by editing a plain-text file, validated at load; live language switching without restart; no new C dependencies or build steps.
- **Negative / trade-offs:** The Qt-native translation tooling is forgone; a resolution layer (translation port, bridge lookup object, missing-key reporting) must be built and maintained; QML code carries key lookups instead of inline text, slightly less direct to read.
- **Follow-ups:** The FR-010 spec defines catalog file layout, key naming convention, locale detection/override, and fallback-chain behavior; `docs/reference/` gains a translations-file reference (catalog location, key rules); `docs/standards/QT-QML.md` gains the no-hard-coded-user-visible-text rule; exit path — keys are mechanism-independent, so migrating catalogs to another format later is a converter script, not a UI rewrite.

---

## Links

- **Research:** None — the comparison lives in this ADR.
- **Related ADRs:** ADR-002 (cxx-qt bridge carries the lookup object), ADR-005 (QML consumes translations), ADR-006 (pure-Rust dependency preference), ADR-007 (plain-text AI-editable file precedent)
- **Docs to sync:** `docs/reference/` translations-file reference (authored by the FR-010 spec tasks); `docs/standards/QT-QML.md` (no hard-coded user-visible text).
