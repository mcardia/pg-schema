---
title: "ADR-013 — Platform baseline: Wayland-only, Qt 6.5+ only"
status: Accepted
---

# ADR-013 — Platform baseline: Wayland-only, Qt 6.5+ only

## Context

pg-schema targets modern KDE and GNOME desktops on Linux (PRD). Both desktops ship Wayland sessions by default, and the platform capabilities the app relies on — system color-scheme detection with live change notification, native file dialogs, the Flatpak Secret portal (ADR-004) — are delivered through XDG desktop portals, which are session-type-agnostic but designed around the Wayland-era desktop. Supporting X11 as a second display stack would mean a second validation matrix (every manual UI pass doubled), X11-specific fallbacks for capabilities portals already provide, and code paths no target user of a new tool in this decade requires. Similarly, Qt releases before 6.5 lack `QStyleHints::colorScheme` (the portal-backed dark/light detection the theming feature is built on), and carrying compatibility shims for older Qt would reintroduce exactly the legacy-baggage problem the project avoids elsewhere. The operator fixed both baselines; this ADR records them so specs can cite a backing decision (AGENTS.md authority model).

---

## Decision drivers

- Modern KDE/GNOME targets: Wayland is the default session on both; portals carry the needed desktop integration
- Single validation matrix: manual UI passes are expensive; doubling them for X11 buys no target user
- The theming feature (FR-009) depends on `QStyleHints::colorScheme`, introduced in Qt 6.5
- No-legacy principle: the project maintains no compatibility code for platforms it does not target (Qt 5 idioms, X11 fallbacks)
- Development machine and CI images provide Qt 6.11; nothing constrains the project to older Qt

---

## Considered options

### A. Support X11 and Wayland, Qt 6.2 LTS floor
- **Pros:** Widest theoretical reach; Qt 6.2 is an LTS.
- **Cons:** Doubles the manual validation matrix; requires X11 fallbacks for color-scheme detection (6.2 lacks `QStyleHints::colorScheme`) and other portal-provided capabilities; maintains code for sessions the target desktops no longer default to.

### B. Wayland-only, Qt 6.5+ floor
- **Pros:** One display stack, one validation matrix; `QStyleHints::colorScheme` and portal-backed integration available unconditionally; no fallback or shim code ever written or tested; matches where KDE and GNOME are and are going.
- **Cons:** Users locked to X11 sessions (legacy setups, some remote-desktop stacks) are unsupported; Qt < 6.5 distributions must install a newer Qt (Flatpak packaging makes this moot).

---

## Decision

pg-schema is **Wayland-only** and requires **Qt 6.5 or newer** (option B). No X11-specific code, workarounds, fallbacks, or validation passes are written or maintained. No compatibility code for Qt releases older than 6.5 exists anywhere in the project. Desktop integration (color scheme, file dialogs, secrets) goes through XDG desktop portals and Qt's portal-backed APIs.

**Rationale:** Every driver points the same way: the target desktops default to Wayland, the features the app needs are portal-backed and complete in Qt 6.5+, and a second display stack would double validation cost while serving no one in the product's audience. The operator fixed both baselines explicitly.

---

## Consequences

- **Positive:** Single manual-validation matrix (KDE + GNOME, Wayland, dark + light); theming rides `QStyleHints::colorScheme` with no fallback path; specs and standards can state platform assumptions unconditionally; smaller, younger codebase.
- **Negative / trade-offs:** X11-session users are out of scope, permanently; distributions shipping Qt < 6.5 need Flatpak or a newer Qt.
- **Follow-ups:** PRD compatibility/validation wording states Wayland-only; all spec validation tasks name Wayland only; `docs/standards/QT-QML.md` states the baseline (already does); the future packaging spec ships Flatpak to neutralize the Qt-floor constraint on older distributions.

---

## Links

- **Research:** None — the baselines are operator-fixed; the capability facts (portal backing, `QStyleHints::colorScheme` since 6.5) are from the Qt 6 documentation.
- **Related ADRs:** ADR-002 (Qt via cxx-qt), ADR-004 (Secret Service / portal), ADR-005 (QML UI — Controls and palette on this baseline)
- **Docs to sync:** `docs/prd.md` compatibility and validation sections; `specs/theming/` baseline attribution; `specs/connection-management/` validation wording.
