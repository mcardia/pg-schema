# app-config.md — App-level configuration area

The file formats pg-schema keeps in its app-level XDG config directory —
state shared across every project, distinct from the per-project directory
(ADR-007) and never containing secrets (ADR-004). Applies to every file
under `~/.config/pg-schema/` (`configdir` in the platform C4 naming
registry, `docs/c4/platform/naming-registry.md`), written and read by the
`configadapter` container (`crates/adapter-config`). Authored by
connection-management (task 9); every later feature that persists
app-level state appends its own section here instead of defining its file
shape in its own spec or plan (AGENTS.md: reference docs own file/data
shapes; plans register changes against them).

---

## Location

The directory is `$XDG_CONFIG_HOME/pg-schema/`, falling back to
`~/.config/pg-schema/` when `$XDG_CONFIG_HOME` is unset (freedesktop.org
XDG Base Directory Specification) — the `configdir` external system in the
naming registry.

One JSON file per app-level concern; a concern never shares its file with
another. This mirrors ADR-007's per-file granularity (one model file per
database schema, a separate layout file), applied here to app-level state
instead of project state. `configdir` is deliberately distinct from
`filesystem` (the per-project directory, ADR-007): connection definitions
and credentials never appear in a project directory (spec.md non-goal;
ADR-007 boundary).

---

## Shared conventions

Every file this document describes — current and future — follows these
rules.

1. **Canonical JSON serialization.** Pretty-printed, stable key order,
   fixed indentation, deterministic array order — ADR-007's canonical
   serialization rule, applied to app-level config (plan.md: "ADR-007's
   serialization rules applied to app config by the same standard"). Any
   edit, by the app, a human, or an AI, produces a minimal diff.
2. **Atomic writes.** Temp-file-plus-rename; a crash mid-write never
   leaves a partial file (ADR-007 rule 1, applied here; plan.md's
   `adapter-config` touchpoint).
3. **`formatVersion`.** Every file is a JSON object carrying a required
   integer `formatVersion`, starting at `1` for a file's first shape. See
   Versioning below.
4. **Strict schema validation.** Each file validates against its published
   JSON Schema in `docs/reference/` on load; unknown top-level or nested
   properties are rejected (`additionalProperties: false`), not silently
   tolerated. This is a deliberate, stricter-than-default policy for this
   security-sensitive directory — see Versioning for the reasoning.
5. **Corrupt/unreadable-file recovery.** A file that fails to parse, fails
   schema validation, or declares a `formatVersion` the running app does
   not recognize is backed up next to the original, the app starts that
   concern with its empty/default state, and a warning states why — never
   a crash. This generalizes spec.md's connection-definition persistence
   exception ("a corrupt definitions file starts the app with an empty
   list plus a warning; the corrupt file is backed up; never a crash") to
   every file in this directory. The exact backup-file naming is an
   adapter implementation detail (task 11 owns it for `connections.json`),
   not fixed by this document.
6. **Metadata-only.** No file under this directory ever stores a secret —
   no password, token, private key, or other credential material. Secrets
   live exclusively in the OS Secret Service or the Flatpak Secret portal,
   reached through `secretsadapter` (ADR-004). This is a hard rule for
   every current and future section of this document, not only for
   connection definitions.

### Versioning policy

- Any change to a file's shape — adding, removing, renaming, or retyping a
  field — bumps that file's `formatVersion` and ships an updated JSON
  Schema plus a migration note in this document's matching section; a
  shape change never lands silently or unversioned.
- Purely additive fields are **not** exempted from the bump. This is a
  deliberate divergence from the more tolerant "unknown fields allowed"
  posture ADR-007 sketches for project files: the smaller, security-
  sensitive surface of app-level config favors a reader that rejects
  anything it does not recognize over one that silently accepts it, so a
  hand-edited or unexpectedly-shaped file can never introduce an
  unrecognized field (secret-shaped or otherwise) into a file the app
  treats as safe.
- On load, the adapter reads `formatVersion`, selects the matching schema,
  and validates strictly against it. A `formatVersion` newer than the
  running app understands is handled exactly like a corrupt file: backup,
  empty/default state, warning — never a crash, never a best-effort
  partial read.
- This policy applies uniformly to every file in `configdir`; a future
  feature adding its own file states its own `formatVersion` starting at
  `1` and follows the same rules.

---

## Connection definitions — `connections.json`

- **Owning feature:** connection-management. The domain type this file
  serializes is `ConnectionDefinition`
  (`crates/core/src/connection/definition.rs`); the persisted identity is
  `DefinitionId` (`crates/core/src/connection/collection.rs`).
- **Location:** `~/.config/pg-schema/connections.json`.
- **Purpose:** durable, app-level, cross-project storage of every saved
  connection definition — metadata only. Per spec.md's
  connection-definition-persistence functional requirement, a project
  references a connection by name; host details and credentials stay out
  of shareable project files (ADR-007 boundary).
- **Written/read by:** the `adapter-config` crate's `DefinitionStore`
  implementation (plan.md). On load, the adapter reconstructs a
  `DefinitionsCollection` with each entry's previously persisted `id`, and
  seeds the collection's id mint past the highest restored id (task 10 —
  this document only defines the shape task 10 reads and writes; it does
  not implement the adapter).

### Shape

Top-level object:

| Field | Type | Required | Description |
|---|---|---|---|
| `formatVersion` | integer | yes | `1` is the only value this document currently defines. |
| `definitions` | array of definition objects | yes | Every saved connection definition. Order is preserved and meaningful: spec.md's "the list shows all saved definitions" mirrors `DefinitionsCollection`'s own insertion order (`crates/core/src/connection/collection.rs`). May be empty. |

Each entry of `definitions`:

| Field | Type | Required | Domain type | Description |
|---|---|---|---|---|
| `id` | integer, ≥ 1 | yes | `DefinitionId` | The collection-minted identity; stable across edits/renames, never reused after a delete. Persisted so a restart's id mint can resume past the highest id on disk. |
| `name` | string, non-blank | yes | `ConnectionName` | The user-assigned, unique label. |
| `host` | string, non-blank | yes | `Host` | Hostname, IP address, or Unix-domain socket directory (libpq convention). |
| `port` | integer, 1–65535 | yes | `Port` | TCP port. |
| `database` | string, non-blank | yes | `DatabaseName` | Target database name. |
| `user` | string, non-blank | yes | `Username` | PostgreSQL role to authenticate as. |
| `tlsMode` | string enum | yes | `TlsMode` | See mapping below. |

No `password` field exists in this shape, ever. `ConnectionDefinition`
carries no password field by construction — "the password is deliberately
absent from this type: credentials live in the OS keyring via
`SecretStore`, never on the definition" (`crates/core/src/connection/definition.rs`).
There is no password for the serializer to write, even by accident.

`tlsMode` mapping:

| JSON value | `TlsMode` variant | Meaning |
|---|---|---|
| `"disable"` | `Disable` | No TLS; the connection is unencrypted. |
| `"require"` | `Require` | TLS required; the server certificate is not verified. |
| `"verifyFull"` | `VerifyFull` | TLS required; the certificate must verify against the trusted root store. |

### Uniqueness invariants

Not expressible as a JSON Schema constraint across array items — enforced
by the adapter (tasks 10–11), not by the published schema:

- `id` is unique across every entry, mirroring `DefinitionsCollection`'s
  identity guarantee.
- `name` is unique across every entry, case-sensitive exact match,
  mirroring `DefinitionsCollection::reject_duplicate_name`
  (`crates/core/src/connection/collection.rs`).

A file violating either invariant is treated as corrupt under the
recovery rule in Shared conventions above.

### Example

```json
{
  "formatVersion": 1,
  "definitions": [
    {
      "id": 1,
      "name": "prod",
      "host": "db.example.com",
      "port": 5432,
      "database": "app",
      "user": "alice",
      "tlsMode": "verifyFull"
    },
    {
      "id": 2,
      "name": "staging",
      "host": "staging.example.com",
      "port": 5432,
      "database": "app",
      "user": "alice",
      "tlsMode": "require"
    }
  ]
}
```

### JSON Schema

Published at `docs/reference/app-config.schema.json`; validates every
`connections.json` file at `formatVersion: 1` per the strict-validation
rule in Shared conventions above.

---

## Language override — `language-override.json`

- **Owning feature:** i18n. The value this file persists maps to
  `crates/ui/src/i18n/selector.rs`'s `LanguageOverride` enum (`System` /
  `Specific(String)`); `crates/adapter-config`'s own
  `LanguageOverrideValue` mirrors that enum locally rather than importing
  it — an adapter crate depends on `pg-schema-core` only, never on `ui`
  (hexagonal layering, ADR-003) — and the UI wiring layer maps between the
  two.
- **Location:** `~/.config/pg-schema/language-override.json`.
- **Purpose:** durable, app-level persistence of the user's manual
  language choice across restarts. Per spec.md's "Settings language
  picker" functional requirement, the effective language derives from
  this persisted override: `"system"` (the default) follows the detected
  system locale; any other value names a specific catalog identifier
  directly.
- **Written/read by:** the `adapter-config` crate's
  `JsonLanguageOverrideStore`. It never validates a specific identifier
  against a catalog registry, and never normalizes or canonicalizes it —
  the value is stored and returned exactly as given. Discovering that a
  persisted identifier no longer names a registered catalog is
  `crates/ui/src/i18n/selector.rs`'s job at resolution time (spec.md: "a
  persisted override for a catalog that no longer exists: fall back to
  system behavior with a notice"), not this file's reader.

### Shape

Top-level object:

| Field | Type | Required | Description |
|---|---|---|---|
| `formatVersion` | integer | yes | `1` is the only value this document currently defines. |
| `override` | string, non-blank | yes | `"system"` selects the detected system locale (the default). Any other non-blank value is a catalog identifier, persisted exactly as given — never normalized, canonicalized, or validated against the registry by this file's reader or writer; matching against the sentinel `"system"` is exact and case-sensitive. |

### Corrupt/missing-value handling

This concern narrows Shared conventions item 5 above for its own file
only. spec.md's "Settings language picker" functional requirement states
its exception plainly: "a corrupt or missing persisted value falls back
to `'system'` silently." A missing file (never yet created) simply
resolves to `"system"` with no recovery at all — the ordinary first-run
case, not a corruption. A file that fails to parse, fails strict
validation (including a blank `override` value), or declares an
unrecognized `formatVersion` is backed up next to the original exactly
like every other file in this directory, and the app proceeds as if the
override were `"system"`; the recovery is still logged (`WARN`, per
docs/standards/logging-errors.md's "corrupt-file recoveries" convention),
but — unlike `connections.json`'s `DefinitionStore::take_recovery_warning`
— no port-level notice is exposed for the UI to surface: spec.md's
"silently" is read here as no user-facing notice at all for this concern,
narrower than the general "a warning states why" phrasing in Shared
conventions above.

### Example

```json
{
  "formatVersion": 1,
  "override": "system"
}
```

```json
{
  "formatVersion": 1,
  "override": "pt-BR"
}
```

### JSON Schema

Published at `docs/reference/language-override.schema.json`; validates
every `language-override.json` file at `formatVersion: 1` per the
strict-validation rule in Shared conventions above.

---

## Recent projects — `recent-projects.json`

- **Owning feature:** project-save-load. The value this file persists is
  a list of project-directory paths — nothing else. spec.md's "Recent
  projects" functional requirement: "The app maintains a recent-projects
  list (paths only) in the app-level config area." No project title, no
  connection name, no host, and no credential ever appears here
  (ADR-004 metadata-only; the same boundary that keeps host details and
  secrets out of a project directory).
- **Location:** `~/.config/pg-schema/recent-projects.json`.
- **Purpose:** durable, app-level, cross-project memory of recently
  opened or saved-as project directories, so the pre-import empty state
  and the workspace shell's Project menu can reopen any of them
  directly (acceptance criterion 10). Presence of a path in this list
  is not a claim that the directory still exists — missing or moved
  directories stay listed until the user removes them
  (`specs/project-save-load/spec.md`: "Missing/moved directories are
  flagged in the list with a remove option").
- **Written/read by:** the `adapter-config` crate's
  `JsonRecentProjectsStore`. It stores and returns each path exactly as
  given — never canonicalized, never resolved, never stated against the
  filesystem. Flagging a listed path as present or missing (`is_dir`)
  and offering remove are the app helper's job
  (`crates/app/src/recent_projects.rs`), not this file's reader.

### Shape

Top-level object:

| Field | Type | Required | Description |
|---|---|---|---|
| `formatVersion` | integer | yes | `1` is the only value this document currently defines. |
| `paths` | array of strings | yes | Recently opened or saved-as project directory paths, most-recent first. Each entry is a non-blank path string and nothing else — no object wrapper, no title, no connection metadata. May be empty. |

### Uniqueness invariants

Not fully expressible as a JSON Schema constraint across array items in
the same way `connections.json`'s id/name uniqueness is not — the
published schema does mark `uniqueItems: true` on `paths`, and the
adapter treats a file that violates it as corrupt under the recovery
rule in Shared conventions above:

- Each path is unique across the array, compared as an exact,
  case-sensitive string match of the persisted value. Re-opening an
  already-listed path does not append a second copy; the app helper
  moves that path to the most-recent (first) position and rewrites the
  file.
- A blank or whitespace-only path is rejected by the published schema
  (`pattern: "\\S"`) and is therefore corrupt.

This document does not cap the list. Neither the owning spec nor this
shape names a maximum length; the adapter does not invent one.

### Corrupt/missing-file handling

This concern follows Shared conventions item 5 in full, matching
`connections.json` rather than language-override's silent narrowing.
spec.md's "Recent projects" exception: "a corrupt recent-list file
resets to empty with a warning, never a crash." A missing file (never
yet created) simply resolves to an empty list with no recovery at all
— the ordinary first-run case, not a corruption. A file that fails to
parse, fails strict validation (including a blank path, a duplicate
path, or an unknown property), or declares an unrecognized
`formatVersion` is backed up next to the original, the app proceeds
with an empty list, the recovery is logged (`WARN`, per
docs/standards/logging-errors.md's "corrupt-file recoveries"
convention), and `JsonRecentProjectsStore::take_recovery_warning`
exposes the same reason for the UI to surface — never a crash.

### Example

```json
{
  "formatVersion": 1,
  "paths": [
    "/home/alice/projects/acme",
    "/home/alice/projects/inventory"
  ]
}
```

```json
{
  "formatVersion": 1,
  "paths": []
}
```

### JSON Schema

Published at `docs/reference/recent-projects.schema.json`; validates
every `recent-projects.json` file at `formatVersion: 1` per the
strict-validation rule in Shared conventions above.

---

## Reserved sections (registered by later features)

This document is the single registry for every app-level config file — a
feature that persists app-level state appends its own top-level section
here (following the template of Connection definitions above: owning
feature, location, purpose, shape table, invariants, example, schema
reference) instead of defining its shape in its own spec or plan.

The following concern is already committed by name in its owning spec
and plan; its file shape is reserved, not decided here:

- **Theme override** — owned by `specs/theming/`. Persists the user's
  manual dark/light/system override across restarts
  (`specs/theming/spec.md`: "Override persistence across restarts in the
  app-level config area"; `specs/theming/plan.md`: registers its section
  in this document).

That concern's file name, key layout, and `formatVersion` starting
shape are not decided by this document — the owning feature decides
and appends its section when its task lands, following the
extension-point convention below.

---

## Extension-point convention

When a feature needs to persist app-level state for the first time:

1. Choose a file name distinct from every file already registered in this
   document, placed directly under `configdir`
   (`~/.config/pg-schema/`) — one concern, one file (Location above).
2. Define the file's JSON shape starting at `formatVersion: 1`, following
   every rule in Shared conventions (canonical serialization, atomic
   writes, strict schema, corrupt-file recovery, metadata-only).
3. Publish a JSON Schema for it in `docs/reference/`, named after the
   concern (e.g. a hypothetical `theme-override.schema.json`), and
   reference it from the new section.
4. Append a new top-level section to this document — never edit or weaken
   a section another feature already registered — following the template
   Connection definitions uses above: owning feature, location, purpose,
   shape table, invariants, example, schema reference.
5. Run `scripts/check-docs.sh` before committing, per the amendment
   protocol (AGENTS.md).

This keeps `docs/reference/app-config.md` the one place a human or an AI
reads to learn every file pg-schema keeps under its app-level config
directory, while leaving each concern's exact shape owned by the feature
that actually needs it.

---

## Backing decisions

- ADR-004 — Secret storage: Freedesktop Secret Service with the Flatpak
  Secret portal (the metadata-only invariant; why secrets never appear in
  any file this document describes).
- ADR-007 — Model/project file format (the canonical-serialization,
  atomic-write, and published-JSON-Schema rules this document applies to
  app-level config by the same standard; also the boundary that keeps
  connections and credentials out of the project directory).
- `specs/connection-management/spec.md` — the connection-definition CRUD
  and persistence functional requirements this file's shape serves.
- `specs/connection-management/plan.md` — names this file's location and
  registers this document as the app-level config area reference.
