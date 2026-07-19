# Development environment requirements

Everything a machine needs to develop, build, and test pg-schema. A fresh environment that satisfies every row of the checklists below can execute any feature's `tasks.md`. Versions state minimums; the dependency policy (latest stable, prompt updates) governs how far ahead to stay.

## Platform assumptions

- Linux desktop, Wayland session (the app is Wayland-only; no X11 development paths)
- KDE or GNOME for manual validation matrices (theming, i18n, portals)
- A user-level Docker (or compatible) daemon for integration tests

## Toolchain

| Requirement | Minimum | Purpose | Verify |
|---|---|---|---|
| Rust (via rustup) | latest stable | All application code | `rustc --version` |
| C++ compiler | GCC 12+ or Clang 15+ | cxx-qt's C++ side | `g++ --version` |
| CMake | 3.24+ | Qt/cxx-qt build integration | `cmake --version` |
| Qt | **6.5+** (base + declarative, with devel headers) | UI toolkit (ADR-002/005); Fedora packages: `qt6-qtbase-devel`, `qt6-qtdeclarative-devel` | `qtpaths6 --qt-version` |
| Qt QML tools | ship with Qt | `qmllint`, `qmlformat`, `qmltestrunner` (QT-QML.md gates) | present under the Qt tools dir (Fedora: `/usr/lib64/qt6/bin/`; add to `PATH` or invoke by path) |
| Docker | any current | Containerized PostgreSQL for integration tests | `docker --version` |

## Cargo dev tools (installed with `cargo install --locked`)

| Tool | Purpose (TESTING.md) |
|---|---|
| `cargo-nextest` | Test runner |
| `cargo-insta` | Snapshot review workflow |
| `cargo-llvm-cov` | Coverage |
| `cargo-audit` | Security-advisory sub-check in `scripts/check-deps-currency.sh` (CI.md gate 5) |

## Container images

Pre-pull the integration-test matrix: `postgres:14`, `postgres:15`, `postgres:16`, `postgres:17` (`docker pull postgres:<v>`). Destructive/integration tests run **only** against disposable containers spawned by the harness — never against a developer's own databases.

## Keyring-backed integration tests (adapter-secrets, optional)

`crates/adapter-secrets`'s integration family (connection-management task 12) is gated behind the
`keyring-integration-tests` cargo feature — off by default, so the default `cargo nextest run --workspace` never
needs a keyring and stays green on a machine with none. It needs only a reachable **session D-Bus** (present on any
logged-in KDE or GNOME Wayland session per the Platform assumptions above); the round-trip sub-test additionally
needs a **running Secret Service provider** (GNOME Keyring or KWallet — either desktop's default already satisfies
this) and skips itself, rather than failing, when none is reachable. No extra package install is required on a
standard KDE/GNOME desktop session; a headless/minimal-WM machine can still run the suite; only the round-trip
sub-test then reports itself skipped.

Run the full opt-in family with:

```bash
cargo nextest run -p adapter-secrets --features keyring-integration-tests
```

## Runtime crates fixed by the corpus

Declared here for orientation; exact versions live in `Cargo.toml` under the dependency policy:

- `cxx-qt`, `cxx-qt-lib`, `cxx-qt-build` — Qt bridge (ADR-002, CXX-QT.md)
- `tokio`, `tokio-postgres`, `rustls` — background runtime and database driver (ADR-006)
- `oo7` — Secret Service / Flatpak Secret portal client (ADR-004)
- `im` — persistent collections for undo snapshots, **only if** the undo-history measurement procedure adopts it over plain `Clone` (ADR-011, specs/undo-history/plan.md)
- `serde`, `serde_json` — project files (ADR-007)
- `fluent` (fluent-rs) — i18n catalogs (ADR-012)
- `tracing`, `tracing-subscriber`, `tracing-appender`, `thiserror` — logging/errors (logging-errors.md)
- `proptest`, `insta`, `testcontainers`, `mockall`, `rstest`, `criterion` — test stack (TESTING.md)

## Verification checklist for a fresh machine

```bash
rustc --version && cargo --version          # rust toolchain
g++ --version | head -1                     # C++ for cxx-qt
cmake --version | head -1
qtpaths6 --qt-version                       # must be >= 6.5
ls /usr/lib64/qt6/bin/qmllint               # or distro equivalent
docker --version && docker image ls postgres --format '{{.Tag}}'
cargo nextest --version && cargo insta --version && cargo llvm-cov --version && cargo audit --version
```

All tooling above is free and open-source, per the tooling policy.
