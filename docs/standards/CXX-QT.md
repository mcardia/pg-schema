# CXX-QT.md — CXX-Qt bridging standard

How Rust↔Qt bridging is written in this project. Applies to all bridge code (planned home: `crates/ui`). Source of authority: the official CXX-Qt book (KDAB), <https://kdab.github.io/cxx-qt/book/>. Qt baseline: **Qt 6.5+ only**.

## Scope and placement

- Bridge code exists **only** in the UI crate. Domain code (`crates/core`) and adapters (`crates/adapter-*`) never depend on `cxx-qt` or `cxx-qt-lib`; they stay pure Rust per the hexagonal architecture (ADR-003).
- The bridge acknowledges that Qt and Rust have different idioms: Qt-facing code follows Qt idioms, Rust-facing code follows Rust idioms (`docs/standards/RUST.md`). Do not force one style onto the other side.

## Bridge module structure

- One QObject per bridge module, one bridge module per file.
- Name the bridge module `qobject`, not `ffi`, so call sites read `qobject::ModelView` (book recommendation).
- QObject classes are declared in `extern "RustQt"` with `#[qobject]` backed by a plain Rust struct (`type MyObject = super::MyObjectRust;`). The backing struct derives or implements `Default` unless a custom `Constructor`/`Initialize` is required.
- Types exposed to QML declare `#[qml_element]` and an explicit `#[namespace]`.

## Naming

- Rust side: `snake_case` functions and fields, per RUST.md.
- Everything visible to QML/C++ carries an explicit `#[cxx_name = "camelCase"]` — never rely on QML calling a `snake_case` name.
- Property names are nouns (`connectionState`), invokables are verbs (`refreshModel`).

## Properties, invokables, signals

- State exposed to QML goes through `#[qproperty]`; mutate only via the generated setters (`set_x`) so change signals are emitted. Never bypass a setter to mutate exposed state.
- Methods callable from QML are declared `#[qinvokable]` in the bridge and implemented **outside** the bridge module on the generated QObject type. Mutating invokables take `self: Pin<&mut Self>`.
- Signal connections return guards (`QMetaObjectConnectionGuard`); store them (e.g., in a `Vec` on the backing struct) and drop them to disconnect. Never leak a connection without an owner.
- Connections that cross threads use `ConnectionType::QueuedConnection` explicitly.

## Threading

- A QObject is touched **only** from the Qt thread. No exceptions.
- QObjects needing background updates implement the `Threading` trait; background code (including the tokio runtime, ADR-006) sends results by queueing closures onto the Qt event loop via `CxxQtThread`. That is the only channel from worker threads into the UI.
- Long-running work (introspection, sync, queries) never runs on the Qt thread.

## Types at the boundary

- Use `cxx_qt_lib` types (`QString`, `QUrl`, `QColor`, …) at the boundary; convert to/from domain types at the bridge edge. Domain types never leak Qt types inward.

## Application entry

- The binary (`crates/app`) follows the standard pattern: `QGuiApplication::new()` → `QQmlApplicationEngine::new()` → `engine.load(qrc QML url)` → `app.exec()`. QML is loaded from compiled resources, not the filesystem.

## Sources

- CXX-Qt book: <https://kdab.github.io/cxx-qt/book/> (bridge structure, traits, threading, signals).
