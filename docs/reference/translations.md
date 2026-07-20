# translations.md — Translation catalog files, key convention and fallback policy

Where pg-schema's per-language Fluent catalogs live, how a translation key is
named, how a lookup falls back when a translation is missing, and what a
translation contributor must provide for a new language to appear in the
settings picker. Authored by the i18n feature's tasks (task 1 of
`specs/i18n/tasks.md`), operationalizing the mechanism ADR-012 decides (key-based
Fluent catalogs resolved in Rust). Applies to every `.ftl` catalog file pg-schema
loads — shipped or user-supplied — and to every key referenced from Rust UI code
or QML through the translation bridge (`crates/ui`).

This document is about catalog **files**. The language **override** the user
picks in settings ("system" or a specific language) is a separate, small
persisted value; its JSON shape is registered in
`docs/reference/app-config.md`'s reserved "Language override" section, owned by
this feature's config-adapter task. Nothing in this document defines that
shape — see app-config.md for it (AGENTS.md: reference docs own file/data
shapes; a section is appended by the feature that needs it, never redefined
elsewhere).

---

## Catalog locations

Both sources below produce the same thing: a `Catalog` keyed by language
identifier (ADR-012). One `.ftl` file holds an entire language — pg-schema does
not split a language's catalog across multiple files by surface or domain;
namespacing by surface/domain is a key-naming convention within that one file
(see Key naming convention below), not a file-layout rule.

### Shipped catalogs

Bundled with the application as embedded resources compiled into the
binary — not separate files an end user finds on disk at runtime, unlike
drop-ins below. One `.ftl` file per shipped language: `en` (the required
complete baseline, enforced by the completeness gate) and `pt-BR` (the reference
translation), per plan.md. A future shipped language is added the same way — a
new file in the same resource set, following every rule in this document.

The exact resource path inside `crates/ui`'s source tree, and how it is
embedded (Qt resource system vs. a Rust-side embed macro), is an implementation
detail owned by the catalog-registry and resources tasks — not fixed by this
document. What this document fixes is the contract every catalog obeys equally
regardless of source: a syntactically valid Fluent file, keyed by one language
identifier, always carrying the reserved `catalog-language-name` key (Drop-in
contract below).

### Drop-in catalogs

Location: `$XDG_DATA_HOME/pg-schema/catalogs/`, falling back to
`~/.local/share/pg-schema/catalogs/` when `$XDG_DATA_HOME` is unset
(freedesktop.org XDG Base Directory Specification) — the `catalogdir` external
system in the platform naming registry
(`docs/c4/platform/naming-registry.md`), deliberately distinct from `configdir`
(`~/.config/pg-schema/`, which persists the language override value, not
catalog files) and from the per-project directory (ADR-007).

The catalog registry (`crates/ui`) scans this directory directly — no adapter
indirection — as one flat listing, non-recursive: a catalog file must sit
directly under `catalogdir`, not in a subdirectory.

Discovery runs once, at application startup (plan.md: "discovers catalogs at
startup"), alongside the scan of shipped resources. A catalog dropped in while
the app is not running is picked up the next time it starts; this is what
satisfies "a new valid catalog file... appears in the settings picker without
rebuild or reinstall" (spec.md) — no filesystem watch is required or implied.
This is unrelated to live language *switching* (plan.md's bridge/`revision`
mechanism), which only re-resolves among languages already registered in the
current session and requires no restart.

---

## Key naming convention

Every message key — the identifier `tr(key)` and `tr(key, args)` look
up — follows one convention, shared by every catalog file and every namespace.

**Format:** lowercase ASCII letters, digits, and hyphens only; hyphens delimit
hierarchical segments, ordered broad to narrow:
`<namespace>-<segment>[-<segment>...]`. No underscores and no dots — dots are
reserved by Fluent's own grammar for attribute access (`message.attribute`),
and one delimiter style keeps keys mechanically easy for a human or an AI
contributor to reproduce without guessing. This fits inside Fluent's identifier
grammar (`[a-zA-Z][a-zA-Z0-9_-]*`) as the project's own, stricter convention.

Examples: `connection-dialog-title`, `settings-language-picker-label`,
`error-connection-refused`.

**Namespace = the owning UI surface or domain area.** A namespace is not
necessarily owned by one feature: the settings dialog is created by i18n and
later extended by theming, so both features contribute keys under the shared
`settings-` namespace (for example `settings-language-picker-label` alongside
a future `settings-theme-mode-label`) — the namespace tracks the surface the
user sees, not the feature that shipped a given key. A feature starting a new
surface picks a new namespace prefix by the same pattern; this document does
not need amending when that happens, since the convention itself — not an
enumeration of namespaces — is what it owns. Illustrative starting points,
not a closed or binding list:

| Feature area | Suggested namespace prefix |
|---|---|
| Connection management | `connection` |
| Settings dialog (shared: i18n, theming) | `settings` |
| Undo/redo | `undo` |
| Reverse engineering / workspace shell | `entity`, `workspace` |
| Diagram canvas | `diagram` |
| Project save/load | `project` |
| Model editing | `model` |
| DDL generation | `ddl` |
| Live sync | `sync` |
| Data browsing | `databrowse` |
| Theming | `theme` |
| Top-level app chrome (window title, common buttons) | `app` |

A surface large enough to need more than one namespace (or a namespace that
turns out too broad) is free to split — this is a naming convention, not a
structural constraint, and splitting never requires touching already-shipped
keys.

**Reserved namespaces** — fixed by this document, not open to a feature's own
choice:

- `catalog-` — catalog self-description metadata, not tied to any UI surface.
  Currently one key: `catalog-language-name` (Drop-in contract below).
- `error-` — the error mapper's namespace (spec.md "Core error mapping"; ADR-003
  boundary). One key per core `ErrorCode` variant, for example
  `error-connection-refused`, `error-invalid-port`. Keeping error keys in their
  own flat, code-addressable namespace — never mixed into a UI-surface
  namespace — makes the error mapper's completeness coverage easy to audit
  (every core error code maps to exactly one `error-*` key) and keeps a key
  a human translator edits for UI copy visibly separate from one the error
  mapper looks up mechanically for a domain error code.

**Stability rule:** once a key ships in the English baseline, its meaning is
fixed for its lifetime. Editing the English text behind a key is normal and
expected (ADR-012's rationale: "stable keys decouple English copy edits from
other languages"); repurposing a key to mean something else is not — that
silently breaks every catalog that still translates the old meaning. Retiring
a key removes it from English and from every catalog in the same change;
saying something new mints a new key instead of reusing an old one.

**Fluent attributes and terms:** a key may carry a Fluent attribute
(`some-key.some-attribute`) for a tightly coupled variant of the same message
(for example a field's label and its own placeholder) when that reads better
than two independent sibling keys — this document has no opinion beyond
Fluent's own syntax on when to use one over the other. Fluent terms
(hyphen-prefixed identifiers such as `-product-name`, referenced only from
inside a catalog via `{ -term }`) are an internal authoring convenience for
translators and are never looked up directly by `tr()`; the naming rules above
govern message keys, not terms.

---

## Fallback policy

**The chain is exactly two steps: active language, then English.** Every
lookup tries the active catalog first; a key missing there falls back to the
English baseline, the terminal step. This is distinct from — and runs after —
locale-to-catalog matching (the language selector's job: resolving the system
locale or a persisted override to *which* catalog becomes active, including
any "closest available catalog" logic). Once a catalog is active, key-level
fallback never chains through a third, intermediate language: it is always
active-then-English, even when the active language itself was chosen as a
close-but-imperfect match to the system locale.

**Only the shipped English catalog must be complete.** The automated
completeness gate (a later task's CI check) verifies that every key referenced
anywhere in QML or Rust UI code — including every `error-*` key the error
mapper needs — exists in English. No other catalog, shipped or drop-in, is held
to that bar: a partial pt-BR catalog, or a partial community-contributed
catalog, is not a validation failure at load time (Drop-in contract below);
its gaps are handled entirely by the fallback chain at lookup time.

**Reporting is deduplicated to once per key, per running session.** Looking up
the same still-missing key repeatedly (a re-rendered dialog, a live language
switch back to the same partial catalog) reports it only the first time; a
fresh app start opens a new session and re-reports the same gap, so a
regression stays visible run over run without flooding the log
(`docs/standards/logging-errors.md`: "i18n fallbacks at WARN, once per key").

**Two severities, matching spec.md exactly:**

- **Fallback (informational):** a key missing in the active language but
  present in English. Expected and unremarkable for any language that is not
  yet complete — this is the normal, designed-for outcome of shipping a
  partial catalog. The English text renders in its place; never a blank.
- **Missing everywhere (defect):** a key absent from English too renders the
  raw key itself as the last resort — never a blank — and is reported at
  defect severity, not as an ordinary fallback. Because the completeness gate
  statically verifies every *referenced* key against English, this path is
  reachable in practice only for a key assembled outside what the gate's
  static extraction can see (for example, built from a runtime value); hitting
  it signals a bug in the calling code, not an ordinary translation gap, which
  is why it is reported more seriously than a plain fallback.

**Interpolation errors never crash.** If the arguments a lookup site passes
don't satisfy what the active catalog's message expects (wrong count, wrong
shape, or a Fluent expression the active bundle can't evaluate), the resolver
renders the English message for that key instead and reports the error — never
a panic, never a blank.

An unmapped core error code (spec.md "Core error mapping") follows the same
defect-severity path as missing-everywhere: a generic message renders with the
code visible, and it is reported as a defect.

---

## Drop-in contract

What a translation contributor — human or AI (ADR-012's supported-input
list; `contributors` in the platform naming registry) — provides for a new
language to appear in the settings picker, or for a shipped language to be
overridden:

1. **File name is the language identifier:** `<language-identifier>.ftl`,
   placed directly under `catalogdir` (Catalog locations above). The
   identifier is a BCP 47 language tag in the same style the naming registry
   and this feature already use for examples (`en`, `pt-BR`) and the one
   `QLocale::system` reports — the identifier the registry keys the catalog
   by and the language selector matches against the system locale.
2. **Valid Fluent syntax:** the file parses as a Fluent (`.ftl`) resource per
   the Fluent Syntax specification (ADR-012's decision basis for `fluent-rs`).
3. **The reserved `catalog-language-name` key**, holding the language's
   self-declared display name — the exact string the settings picker shows for
   this catalog (spec.md: "shown by its self-declared language name"). For
   example: `catalog-language-name = Português (Brasil)`. This key is part of
   what "valid" means for a catalog, alongside Fluent syntax — a catalog is
   registered, and appears in the picker, only once both hold.
4. Every other key is optional. A catalog with only `catalog-language-name`
   and a handful of message keys is valid; the fallback policy above covers
   everything else through English.

**Validation on load** distinguishes three ways a candidate catalog fails, all
excluded and all reported, with the app continuing on the remaining catalogs
(spec.md: "the app stays fully usable through the fallback chain"):

- **Invalid Fluent syntax** — reported with the file path and the position
  (line and column) where the parser failed, plus the reason (spec.md: "the
  problem is reported with file and position").
- **Missing the required `catalog-language-name` key** — a file that parses
  cleanly but never defines that key. Reported with the file path and the
  reason (no specific position applies to a whole-file omission the way it
  does to a syntax error).
- **A message or term identifier defined more than once within the same
  file** — Fluent's grammar permits a repeated identifier to parse cleanly;
  only registering the parsed file catches the collision. Reported with the
  file path, the reason, and the duplicated key (no position, for the same
  reason as the missing-key case above).

**Override with notice:** a drop-in whose language identifier exactly matches
an already-shipped catalog's identifier replaces it wholesale — every key
comes from the drop-in file, not a per-key merge with the shipped one — and
this is reported as a notice, not a warning: an intentional, sanctioned
override (spec.md), not a defect. If that drop-in itself fails validation
(any way above), it is excluded like any other invalid catalog and the
shipped catalog it would have overridden stays registered and active — an
invalid override attempt never removes a working shipped language.

**Contributor checklist:**

- Name the file after the language identifier, drop it directly into
  `catalogdir`.
- Write valid Fluent; include `catalog-language-name` with the language's own
  name for itself.
- Reuse existing message keys where the same UI text already has one; mint a
  new key, following the naming convention above, only for text that has none
  yet.
- Restart the app — discovery is startup-time, not live — and the language
  appears (or overrides its shipped counterpart) in the settings picker.

---

## Backing decisions

- ADR-012 — key-based Fluent catalogs resolved in Rust: the catalog
  mechanism, one `.ftl` file per language, fallback chain, drop-in languages,
  and the `contributors` supported-input list this document's drop-in
  contract serves.
- ADR-003 — hexagonal architecture: the core emits typed error codes, never
  text, which is why `error-` is a reserved, code-addressable key namespace
  rather than an ordinary UI-surface one.
- ADR-007 — plain-text, documented, externally editable file precedent,
  applied here to `.ftl` catalogs the same way it is applied to project files.
- `specs/i18n/spec.md` — the acceptance criteria and functional requirements
  this document operationalizes (catalog discovery/loading, fallback and
  reporting, key convention and completeness, core error mapping, settings
  language picker).
- `specs/i18n/plan.md` — names the catalog registry, language selector,
  resolver, translation bridge, and error mapper this document's rules are
  read and enforced by, and registers the language-override's file-shape
  cross-reference into `docs/reference/app-config.md`.
- `docs/c4/platform/naming-registry.md` — the `catalogdir` and `configdir`
  external-system rows this document's locations reuse verbatim.
