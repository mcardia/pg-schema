---
title: "ADR-004 — Secret storage: Freedesktop Secret Service with Flatpak Secret portal"
status: Accepted
---

# ADR-004 — Secret storage: Freedesktop Secret Service with Flatpak Secret portal

## Context

pg-schema stores saved PostgreSQL connections (PRD FR-001). The PRD's security target forbids storing passwords in plain text. The app targets KDE and GNOME natively (ADR-002) and ships as .deb, .rpm, and Flatpak — the Flatpak sandbox changes how keyring access works, so the mechanism must cover both sandboxed and unsandboxed installs.

---

## Decision drivers

- Passwords must never be stored in plain text (PRD non-functional target)
- Native integration with both KDE and GNOME, consistent with ADR-001/ADR-002
- Must work identically across .deb, .rpm, and Flatpak installs, including the Flatpak sandbox
- No additional unlock UX of our own (no master-password prompt per session)
- Free/OSS tooling only; mature Rust support

---

## Considered options

### Freedesktop Secret Service (D-Bus) + XDG Secret portal for Flatpak
- **Most Native:** The standard Linux keyring API — backed by GNOME Keyring on GNOME and KWallet (Secret Service implementation since Plasma 5.97+) on KDE; KeePassXC can also serve it. Secrets unlock with the user session and are manageable in the desktop's own keyring UI.
- **Most Used:** The de-facto mechanism for Linux desktop applications; mature Rust crates (`oo7`, `keyring`).
- **Future-Proof:** The XDG Secret portal is the sanctioned path for sandboxed apps — it hands the app a master key to encrypt a local store; `oo7` handles both the D-Bus and portal paths transparently.
- **Pros:** Satisfies the no-plain-text target with OS-level encryption at rest; native on both desktops; no unlock UX of our own; single code path via `oo7` across all three package formats.
- **Cons:** Depends on a running keyring daemon outside Flatpak; behavior varies slightly across desktop environments.

### App-managed encrypted store with a master password
- **Most Native:** Native to nothing — a parallel mechanism beside the OS keyring (the DBeaver/pgAdmin approach).
- **Most Used:** Common in cross-platform Java tools that cannot rely on OS keyrings.
- **Future-Proof:** Fully portable, including headless use, but the key-management burden (format, KDF, migration) is permanently ours.
- **Pros:** Identical behavior everywhere; no D-Bus/daemon dependency.
- **Cons:** Master-password prompt every session; we own crypto and key management; ignores OS infrastructure and both desktops' keyring UIs.

### PostgreSQL `~/.pgpass` convention
- **Most Native:** PostgreSQL's own mechanism; every DBA knows it.
- **Most Used:** Ubiquitous in server-side tooling.
- **Future-Proof:** Stable forever, but plain text by design (0600 file permissions only).
- **Pros:** Zero implementation cost; ecosystem familiarity.
- **Cons:** Plain text — directly violates the PRD security target. Rejected.

---

## Decision

pg-schema stores connection credentials via the **Freedesktop Secret Service API, using the XDG Secret portal when sandboxed (Flatpak)** — implemented through a single abstraction (the `oo7` crate path) covering both modes.

**Rationale:** It is the only option that satisfies every driver at once: OS-level encryption at rest (no plain text), native integration with both GNOME Keyring and KWallet consistent with the project's native-desktop identity, a sanctioned sandbox path for Flatpak, and no master-password UX of our own. The app-managed store adds session friction and makes us own crypto; `.pgpass` fails the security target outright.

---

## Consequences

- **Positive:** Credentials encrypted at rest by the OS, unlocked with the user session, visible and manageable in the desktop's native keyring tools; one code path across .deb, .rpm, and Flatpak.
- **Negative / trade-offs:** Dependency on a keyring daemon in non-Flatpak installs — on systems without one (minimal WMs, headless), persistent credential storage is unavailable; accepted, since KDE and GNOME are the supported targets.
- **Follow-ups:** When no Secret Service is available, degrade gracefully: connections work with session-only credentials (password held in memory, re-entered next session) and the UI states why persistence is off. Convenience *import* from an existing `~/.pgpass` (read-only) may be considered in the spec. Secret-handling behavior belongs to the FR-001 spec; this ADR fixes only the mechanism.

---

## Links

- **Research:** None — the comparison lives in this ADR.
- **Related ADRs:** ADR-001 (Rust), ADR-002 (Qt/native desktop integration — same integration principle applied to secrets)
- **Docs to sync:** `docs/prd.md` (candidate ADR list — this decision is now recorded)
