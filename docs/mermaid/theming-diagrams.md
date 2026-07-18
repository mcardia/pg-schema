# Theming — Behavior and Relationship Diagrams

## Overview

These diagrams capture the runtime behavior of the theming feature: how the app resolves an effective dark/light scheme at startup, how it follows the system preference live, how a manual override changes and suppresses that following, and how a single theme definition feeds every UI surface. Structural (C4) views are intentionally excluded and owned by the C4 generator. Participant and system names reuse the platform naming registry verbatim (User, App, XDG Desktop Portal); internal `crates/ui` components (theme controller, theme singleton, settings dialog) and the reused `crates/adapter-config` are named descriptively, as they are not registry containers.

---

## Identified Elements

### External Flows
- User selects a theme mode (system / dark / light) in the settings dialog.
- XDG Desktop Portal reports the system color-scheme preference and emits a change signal on Wayland (KDE and GNOME).

### Internal Processes
- App startup reads the persisted override and initializes the theme controller before the first window.
- The theme controller resolves an effective scheme from the override plus the system preference.
- The theme controller subscribes to the color-scheme change signal and re-resolves while in system mode.
- The override is persisted through the app-level config adapter, with corrupt or missing values falling back to system mode.

### Behavior Variations
- Override wins: dark or light applies immediately and suppresses system following.
- System mode: the effective scheme follows the live preference signal.
- Undetectable preference: an unknown scheme resolves to light while staying in system mode.

### Public Contracts
- One theme singleton exposing semantic color roles (background, surface, text, line, selection, warning, destructive), one value set per scheme.
- Every surface — Controls styling, diagram canvas, data grid, dialogs — consumes theme roles, never literal colors.

---

## Diagrams

### 1. Startup theme initialization

End-to-end main flow when the app launches. The App reads the persisted override from the config adapter and initializes the theme controller before showing the first window. The controller queries the current system color scheme, resolves the effective scheme, and pushes it to the theme singleton, which supplies role colors to every surface. A corrupt or missing override value falls back to system mode before resolution.

```mermaid
sequenceDiagram
    participant App as App
    participant Config as Config Adapter
    participant Ctrl as Theme Controller
    participant Portal as XDG Desktop Portal
    participant Theme as Theme Singleton
    participant Surfaces as UI Surfaces

    App->>Config: Read persisted override
    Config-->>App: Override or fallback
    Note over App,Config: Corrupt or missing value<br/>falls back to system mode
    App->>Ctrl: Initialize with override
    Ctrl->>Portal: Query color scheme
    Portal-->>Ctrl: Dark, light or unknown
    Ctrl->>Ctrl: Resolve effective scheme
    Ctrl->>Theme: Set active scheme
    Theme-->>Surfaces: Provide role colors
    Note over Ctrl,Surfaces: Completed before<br/>first window shown
```

Notes: The system query and change subscription ride on the Qt 6.5+ `QStyleHints::colorScheme` mechanism, portal-backed on Wayland. UI Surfaces stands for Controls styling, the diagram canvas, the data grid, and dialogs, all consuming the same singleton.

---

### 2. Live system preference change

Behavior when the desktop preference flips while the app runs. The portal signal reaches the controller, which acts only in system mode: it re-resolves and updates the singleton, switching every surface live with no restart. While a manual override is active the change is ignored, so the app stays on the overridden scheme.

```mermaid
sequenceDiagram
    participant Portal as XDG Desktop Portal
    participant Ctrl as Theme Controller
    participant Theme as Theme Singleton
    participant Surfaces as UI Surfaces

    Portal->>Ctrl: Color scheme changed
    alt System mode
        Ctrl->>Ctrl: Resolve effective scheme
        Ctrl->>Theme: Update active scheme
        Theme-->>Surfaces: Re-provide role colors
    else Override active
        Ctrl->>Ctrl: Ignore change
    end
```

Notes: This live path works identically on KDE and GNOME because detection rides on the shared portal color-scheme key. No restart and no desktop-specific branch are involved.

---

### 3. User changes the override

Interaction when the user picks a mode in the settings dialog. The choice is persisted immediately through the config adapter. Dark and light apply at once and suppress following; choosing system re-reads the current preference, applies it, and resumes following. The singleton then refreshes role colors across all surfaces.

```mermaid
sequenceDiagram
    actor User as User
    participant Dialog as Settings Dialog
    participant Ctrl as Theme Controller
    participant Config as Config Adapter
    participant Portal as XDG Desktop Portal
    participant Theme as Theme Singleton
    participant Surfaces as UI Surfaces

    User->>Dialog: Select system, dark or light
    Dialog->>Ctrl: Set override
    Ctrl->>Config: Persist override
    alt Override is dark or light
        Ctrl->>Theme: Apply chosen scheme
        Note over Ctrl: Suppress system following
    else Override is system
        Ctrl->>Portal: Read current scheme
        Portal-->>Ctrl: Dark or light
        Ctrl->>Theme: Apply system scheme
        Note over Ctrl: Resume system following
    end
    Theme-->>Surfaces: Update role colors
```

Notes: Persistence uses the app-level config area shared with connection management, in its own file. Switching back to system immediately re-applies the live preference, satisfying the resume-following criterion.

---

### 4. Effective scheme resolution

The non-obvious core algorithm the controller runs on every startup, override change, and system signal. A set override wins outright and yields its own scheme. In system mode the controller reads the system scheme; a detected dark or light applies directly, and an unknown or undetectable scheme defaults to light while the app stays in system mode.

```mermaid
flowchart TD
    Start([Resolve effective scheme]) --> Q1{Override active?}
    Q1 -- Dark or light --> UseOverride[Use override scheme]
    Q1 -- System mode --> Read[Read system scheme]
    Read --> Q2{Scheme detected?}
    Q2 -- Dark --> ApplyDark[Apply dark]
    Q2 -- Light --> ApplyLight[Apply light]
    Q2 -- Unknown --> Fallback[Default to light]
    UseOverride --> Done([Effective scheme ready])
    ApplyDark --> Done
    ApplyLight --> Done
    Fallback --> Done
```

Notes: The unknown branch keeps the mode as system and keeps listening, so the app adopts the real preference as soon as the portal answers. This single function backs the unit tests for override-wins, system-follow, and unknown-to-light.

---

### 5. Override mode states

State view of the three-state control and the following behavior tied to each mode. System-following applies the live preference and re-applies it on every system change (self-transition). The dark and light override states ignore system changes; selecting system from either returns to following and re-applies the current preference. Startup with a corrupt or missing value enters system-following.

```mermaid
stateDiagram-v2
    [*] --> SystemFollowing : default or corrupt value
    SystemFollowing --> DarkOverride : select dark
    SystemFollowing --> LightOverride : select light
    DarkOverride --> LightOverride : select light
    DarkOverride --> SystemFollowing : select system
    LightOverride --> DarkOverride : select dark
    LightOverride --> SystemFollowing : select system
    SystemFollowing --> SystemFollowing : system preference changed
```

Notes: Only SystemFollowing reacts to preference changes; DarkOverride and LightOverride hold their scheme regardless of the portal signal. Every transition persists the new override through the config adapter.

---

### 6. Theme roles and consuming surfaces

Contract view of the single theme definition. The controller resolves the effective scheme and sets it on the theme singleton, which exposes the semantic color roles with one value set per scheme. Each UI surface consumes those roles instead of literal colors, which is the central standards rule for this feature. This is the relationship that guarantees full-surface coverage in both themes.

```mermaid
classDiagram
    class ThemeController {
        +Mode override
        +Scheme effectiveScheme
        +resolveEffectiveScheme()
    }
    class ThemeSingleton {
        +Scheme scheme
        +Color background
        +Color surface
        +Color text
        +Color line
        +Color selection
        +Color warning
        +Color destructive
    }
    class ControlsStyle
    class DiagramCanvas
    class DataGrid
    class Dialogs

    ThemeController --> ThemeSingleton : sets scheme
    ThemeSingleton <.. ControlsStyle : consumes roles
    ThemeSingleton <.. DiagramCanvas : consumes roles
    ThemeSingleton <.. DataGrid : consumes roles
    ThemeSingleton <.. Dialogs : consumes roles
```

Notes: Mode is one of system, dark or light; Scheme is dark or light. DiagramCanvas roles include table nodes, connectors, selection highlights, and warning accents. No surface defines literal colors — the QT-QML.md rule keeps present and future surfaces on these roles.
