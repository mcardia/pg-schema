# Internationalization (i18n) — Behavior and Relationship Diagrams

## Overview

These diagrams capture the runtime behavior of the i18n feature: how the app discovers and validates catalogs at startup, how it resolves an effective language from the persisted override plus the system locale, how it switches language live without restart, how a key lookup falls down the chain to English, and how the domain core stays text-free by emitting codes that the UI maps to keys. Structural (C4) views are intentionally excluded and owned by the C4 generator. Participant and system names reuse the platform naming registry verbatim (User, App, Domain Core); internal `crates/ui` components (catalog registry, language selector, resolver, translation bridge, error mapper) and the reused `crates/adapter-config` are named descriptively, as they are not registry containers.

---

## Identified Elements

### External Flows
- User picks a language ("system" or a specific catalog) in the settings dialog.
- The KDE/GNOME system locale (read through `QLocale::system`) changes while the app runs.
- Translation contributors drop a valid `.ftl` catalog into the user catalog directory.

### Internal Processes
- App startup reads the persisted override and initializes the registry and selector before the first window.
- The catalog registry discovers shipped and drop-in catalogs, validates each, excludes malformed ones, and lets drop-ins override shipped languages.
- The language selector combines the override with the detected locale to resolve the closest registered catalog, defaulting to English.
- The resolver holds the active bundle plus the English baseline and reports each fallback or missing key once per session.
- The translation bridge exposes `tr` invokables and a `revision` property that drives live re-evaluation of every bound text.

### Behavior Variations
- Override wins: a specific language applies directly and ignores system-locale changes.
- System mode: the effective language follows the live system locale.
- Stale override (catalog removed) or undetectable locale resolves back to system behavior or English.

### Public Contracts
- One translation bridge singleton exposing `tr(key)` / `tr(key, args)` and a `revision` property.
- The resolver's active-then-English fallback contract; the error mapper turning core error codes into message keys.
- The English catalog as the complete baseline, enforced by an automated completeness gate.

---

## Diagrams

### 1. Startup catalog load and language resolution

The end-to-end main flow when the app launches. The App reads the persisted override from the config adapter, then initializes the catalog registry, which discovers shipped and drop-in catalogs and registers valid languages. The language selector resolves the effective language from the override and the system locale, and the resolver activates the matching bundle alongside the English baseline. The translation bridge then supplies text to every UI surface before the first window is shown.

```mermaid
sequenceDiagram
    participant App as App
    participant Config as Config Adapter
    participant Registry as Catalog Registry
    participant Selector as Language Selector
    participant Resolver as Resolver
    participant Bridge as Translation Bridge
    participant Surfaces as UI Surfaces

    App->>Config: Read persisted override
    Config-->>App: Override or fallback
    Note over App,Config: Corrupt or missing value<br/>falls back to system mode
    App->>Registry: Discover and load catalogs
    Note over Registry: Shipped resources plus user<br/>drop-ins, validated on load
    Registry-->>App: Registered languages
    App->>Selector: Resolve effective language
    Selector->>Selector: Combine override<br/>and system locale
    Selector->>Resolver: Activate resolved language
    Resolver->>Resolver: Load active bundle<br/>and English baseline
    App->>Bridge: Initialize with resolver
    Bridge-->>Surfaces: Provide translated text
    Note over Resolver,Surfaces: Completed before<br/>first window shown
```

Notes: Locale detection rides on Qt's `QLocale::system`, which reflects the KDE/GNOME setting on Wayland. UI Surfaces stands for every QML text binding across all feature surfaces, which consume keys through the bridge per the QT-QML.md rule.

---

### 2. Live language switching

Behavior when the language changes while the app runs, from either of two triggers. A settings selection sets and persists a new override; a system-locale change is acted on only while the app is in system mode. Either way the selector re-resolves the effective language, the resolver swaps the active bundle, and the bridge bumps its `revision`. Because every QML text binding references `revision`, all visible text re-evaluates at once with no restart.

```mermaid
sequenceDiagram
    actor User as User
    participant Dialog as Settings Dialog
    participant Locale as System Locale
    participant Selector as Language Selector
    participant Config as Config Adapter
    participant Resolver as Resolver
    participant Bridge as Translation Bridge
    participant Surfaces as UI Surfaces

    alt User selects a language
        User->>Dialog: Pick language or system
        Dialog->>Selector: Set override
        Selector->>Config: Persist override
    else System locale changed
        Locale->>Selector: Locale changed
        Note over Selector: Acted on only<br/>in system mode
    end
    Selector->>Selector: Re-resolve effective language
    Selector->>Resolver: Swap active bundle
    Resolver-->>Bridge: New active language
    Bridge->>Bridge: Bump revision
    Bridge-->>Surfaces: Re-evaluate bound text
```

Notes: This is the standard live-retranslate pattern: no restart and no desktop-specific branch. Switching the override back to "system" re-resolves against the current locale, so the UI immediately follows the desktop again.

---

### 3. Key resolution and fallback chain

The non-obvious lookup algorithm the resolver runs for every string. It tries the active language first, then falls down to English, reporting each fallback once per session; a key missing everywhere renders the raw key as a last resort and is reported as a defect. Interpolation errors never crash: the English message renders and the error is reported. This single function guarantees no blank and no raw key on the happy path.

```mermaid
flowchart TD
    Start([Lookup key]) --> Q1{In active language?}
    Q1 -- Found --> Render[Render message]
    Q1 -- Missing --> Report1[Report fallback once]
    Report1 --> Q2{Key in English?}
    Q2 -- Found --> Render
    Q2 -- Missing everywhere --> Raw[Render raw key]
    Raw --> Defect[Report missing-key defect]
    Render --> Q3{Interpolation valid?}
    Q3 -- Yes --> Done([Text shown])
    Q3 -- No --> Eng[Render English message]
    Eng --> ReportI[Report interpolation error]
    ReportI --> Done
    Defect --> Done
```

Notes: Reporting is once per key per session to avoid log flooding. Fluent semantics (plurals, selectors, interpolation) resolve inside the catalog per language, so the resolver never does naive string substitution.

---

### 4. Effective language resolution

The selection algorithm the selector runs on startup and on every override or locale change. A specific override is used directly when its catalog is still registered; a stale override (catalog removed) drops to system behavior with a notice. In system mode the detected locale resolves to an exact or closest catalog, and an undetectable locale or no match resolves to English while staying in system mode.

```mermaid
flowchart TD
    Start([Resolve effective language]) --> Q1{Persisted override?}
    Q1 -- Specific language --> Q2{Catalog still registered?}
    Q1 -- System default --> Detect[Read system locale]
    Q2 -- Yes --> UseSpecific[Use selected language]
    Q2 -- No, stale --> Notice[Notice stale override]
    Notice --> Detect
    Detect --> Q3{Locale detectable?}
    Q3 -- No --> English[Use English]
    Q3 -- Yes --> Q4{Matching catalog?}
    Q4 -- Exact or closest --> UseSystem[Use matched language]
    Q4 -- None --> English
    UseSpecific --> Done([Effective language ready])
    UseSystem --> Done
    English --> Done
```

Notes: The stale-override path keeps the app usable by reverting to system behavior rather than failing. English is the guaranteed terminal, so resolution always yields a usable language.

---

### 5. Catalog discovery and validation

The per-catalog decision logic behind the startup load. The registry scans shipped resources and then the user catalog directory, processing each candidate: a malformed file is reported with file and position and excluded, while the app continues with the rest. A valid drop-in for an already-shipped language overrides it and is reported as a notice; a valid new language registers directly.

```mermaid
flowchart TD
    Start([Discover catalogs]) --> Shipped[Scan shipped resources]
    Shipped --> Dropins[Scan drop-in directory]
    Dropins --> Loop{Next candidate catalog}
    Loop -- Catalog --> Valid{Valid Fluent file?}
    Valid -- No --> ReportBad[Report file position]
    ReportBad --> Exclude[Exclude catalog]
    Exclude --> Loop
    Valid -- Yes --> Dup{Language already shipped?}
    Dup -- Drop-in override --> NoticeOverride[Notice override]
    Dup -- New language --> Register[Register by language]
    NoticeOverride --> Register
    Register --> Loop
    Loop -- Done --> Ready([Registry ready])
```

Notes: Registration is keyed by language identifier, so a drop-in with the same identifier replaces the shipped bundle. A newly dropped valid catalog appears in the settings picker without a rebuild.

---

### 6. Override mode states

State view of the language-mode control and what reacts to a system-locale change. System mode follows the live locale and re-resolves on every system change (self-transition). A specific-language override holds its language and ignores system changes; selecting another language moves directly between specifics, and selecting "system" returns to following. Startup with a corrupt or missing value, or a selected catalog that no longer exists, enters system mode.

```mermaid
stateDiagram-v2
    [*] --> SystemMode : default or corrupt value
    SystemMode --> SpecificLanguage : select a language
    SpecificLanguage --> SpecificLanguage : select another language
    SpecificLanguage --> SystemMode : select system
    SpecificLanguage --> SystemMode : selected catalog removed
    SystemMode --> SystemMode : system locale changed
```

Notes: Only SystemMode reacts to locale changes; SpecificLanguage holds its language regardless. Every transition persists the new override through the config adapter, and the removed-catalog transition also raises a stale-override notice.

---

### 7. Resolution contracts

Contract view of the i18n module's collaborating types. The language selector queries the registry for available languages and activates one on the resolver, which reads bundles from the registry and serves lookups through the active-then-English chain. QML surfaces bind to the translation bridge's `tr` invokables and `revision` property; the error mapper turns a core error code into a message key that flows through the same bridge. This is the relationship that keeps every string behind a key.

```mermaid
classDiagram
    class CatalogRegistry {
        +discover()
        +register(language)
        +availableLanguages()
    }
    class LanguageSelector {
        +String override
        +resolveEffective()
    }
    class Resolver {
        +Bundle activeBundle
        +Bundle englishBaseline
        +lookup(key)
        +lookup(key, args)
    }
    class TranslationBridge {
        +int revision
        +tr(key)
        +tr(key, args)
    }
    class ErrorMapper {
        +keyForCode(code)
    }
    class UISurfaces

    LanguageSelector --> CatalogRegistry : queries languages
    LanguageSelector --> Resolver : activates language
    Resolver --> CatalogRegistry : reads bundles
    TranslationBridge --> Resolver : delegates lookups
    ErrorMapper --> TranslationBridge : resolves code keys
    UISurfaces ..> TranslationBridge : bind tr and revision
```

Notes: The English baseline is the completeness reference: an automated gate asserts every key referenced in QML and Rust UI code, including error-mapper keys, exists in it. The bridge is the single QML-facing object, so no surface holds literal user-visible text.

---

### 8. Core error code to message key

How the text-free domain core reaches the user (ADR-003 boundary). The core emits a typed error code with parameters and never any user-visible text. The UI error mapper looks up the message key for the code: a mapped code resolves through the bridge and resolver into a localized message, while an unmapped code renders a generic message with the code visible and is reported as a defect.

```mermaid
sequenceDiagram
    participant Core as Domain Core
    participant Mapper as Error Mapper
    participant Bridge as Translation Bridge
    participant Resolver as Resolver
    participant Surfaces as UI Surfaces

    Core-->>Mapper: Error code with parameters
    Mapper->>Mapper: Look up message key
    alt Code mapped
        Mapper->>Bridge: Request text for key
        Bridge->>Resolver: Resolve key with args
        Resolver-->>Bridge: Localized message
    else Code unmapped
        Mapper->>Bridge: Request generic message
        Note over Mapper,Bridge: Show code and<br/>report defect
    end
    Bridge-->>Surfaces: Display message
```

Notes: Error-mapper keys are covered by the same completeness gate as ordinary UI keys. Keeping codes in the core and text in the UI honors the hexagonal boundary and keeps logs English while the UI localizes.
