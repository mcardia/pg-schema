//! Tracing scaffolding: subscriber composition, the `EnvFilter` policy, the
//! rotating file appender under the XDG state directory, and the panic
//! hook — per `docs/standards/logging-errors.md`.
//!
//! Wired once, at process startup, by `crates/app`'s `main()` — the
//! composition root (ADR-003). `crates/core` and the adapters stay pure and
//! only ever call the `tracing` macros; they never touch subscriber setup.

use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::{env, fs};

use anyhow::Context;
use tracing_appender::non_blocking::{NonBlocking, WorkerGuard};
use tracing_appender::rolling::{InitError, RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::format::FmtSpan;
use tracing_subscriber::prelude::*;

/// Directory-name segment pg-schema uses under the XDG state home.
const APP_DIR_NAME: &str = "pg-schema";

/// Log file prefix; `tracing_appender` appends the rotation date suffix.
const LOG_FILE_PREFIX: &str = "pg-schema.log";

/// Default `EnvFilter` directive for the stderr layer when `RUST_LOG` is unset.
const DEFAULT_STDERR_DIRECTIVE: &str = "info";

/// Default `EnvFilter` directive for the file layer when `RUST_LOG` is unset.
const DEFAULT_FILE_DIRECTIVE: &str = "debug";

/// Resolves `<state-home>/pg-schema/logs` from explicit inputs (pure — no
/// environment reads) so the XDG fallback chain (`XDG_STATE_HOME`, else
/// `$HOME/.local/state`) is unit-testable without mutating process-global
/// environment state (`std::env::set_var` is `unsafe` since it races with
/// reads from other threads, so tests pass values in directly instead).
fn resolve_log_dir(xdg_state_home: Option<&str>, home: Option<&str>) -> Option<PathBuf> {
    // A plain `fn` item, not a closure: closures are not generic over
    // lifetimes, but this is called below with two independently elided
    // lifetimes (`xdg_state_home`'s and `home`'s).
    fn non_empty(value: Option<&str>) -> Option<&str> {
        value.filter(|v| !v.is_empty())
    }

    let state_home = match non_empty(xdg_state_home) {
        Some(value) => PathBuf::from(value),
        None => {
            let home = non_empty(home)?;
            PathBuf::from(home).join(".local").join("state")
        }
    };
    Some(state_home.join(APP_DIR_NAME).join("logs"))
}

/// Resolves the real log directory from the process environment.
fn log_dir() -> Option<PathBuf> {
    resolve_log_dir(
        env::var("XDG_STATE_HOME").ok().as_deref(),
        env::var("HOME").ok().as_deref(),
    )
}

/// Builds an `EnvFilter` for one layer. `RUST_LOG` (EnvFilter syntax), when
/// set and non-blank, overrides the default directive for *both* layers
/// (logging-errors.md "Output and configuration"); this function takes the
/// value as a parameter rather than reading the environment directly, so
/// both branches are deterministically testable.
fn build_env_filter(rust_log: Option<&str>, default_directive: &str) -> EnvFilter {
    match rust_log.filter(|value| !value.trim().is_empty()) {
        Some(value) => EnvFilter::new(value),
        None => EnvFilter::new(default_directive),
    }
}

/// Builds the daily-rotating file appender's non-blocking writer. The
/// directory is created on first write if missing. The caller must keep
/// the returned [`WorkerGuard`] alive for the process lifetime — dropping
/// it flushes and joins the writer thread, which is what gives an uncaught
/// panic unwinding through `main` a flush before exit (logging-errors.md:
/// "panic hook that logs and flushes before exit").
fn build_file_writer(dir: &Path) -> Result<(NonBlocking, WorkerGuard), InitError> {
    let appender: RollingFileAppender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix(LOG_FILE_PREFIX)
        .build(dir)?;
    Ok(tracing_appender::non_blocking(appender))
}

/// Installs a panic hook that logs the panic (message + location) via
/// `tracing::error!` before delegating to the previously installed hook —
/// preserving the default/user-visible panic output while also getting the
/// panic into the structured log (logging-errors.md: crates/app owns "the
/// panic hook that logs and flushes before exit").
fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic_info| {
        let location = panic_info
            .location()
            .map(ToString::to_string)
            .unwrap_or_else(|| "unknown location".to_string());
        let message = panic_payload_message(panic_info.payload());
        tracing::error!(location = %location, message = %message, "panic");
        previous(panic_info);
    }));
}

/// Extracts a human-readable message from a panic payload; panics carry
/// either a `&str` (the common `panic!("literal")` case) or a `String`
/// (e.g. `panic!("{}", formatted)`), never anything else in practice.
fn panic_payload_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "non-string panic payload".to_string()
    }
}

/// Builds the layered subscriber: compact `INFO`+ to stderr (colored only
/// when stderr is a real terminal), verbose `DEBUG`+ (with span-close
/// timing) to the rotating file — both filtered per the `EnvFilter`/
/// `RUST_LOG` rules above.
fn build_subscriber(
    rust_log: Option<&str>,
    file_writer: NonBlocking,
) -> impl tracing::Subscriber + Send + Sync + 'static {
    let stderr_layer = tracing_subscriber::fmt::layer()
        .with_ansi(io::stderr().is_terminal())
        .with_writer(io::stderr)
        .with_filter(build_env_filter(rust_log, DEFAULT_STDERR_DIRECTIVE));

    let file_layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_span_events(FmtSpan::CLOSE)
        .with_writer(file_writer)
        .with_filter(build_env_filter(rust_log, DEFAULT_FILE_DIRECTIVE));

    tracing_subscriber::registry()
        .with(stderr_layer)
        .with(file_layer)
}

/// Wires the process-wide `tracing` subscriber and panic hook against the
/// given log directory. This is the testable core; [`init`] is the real
/// entry point and resolves the directory from the environment. Taking the
/// directory as a parameter lets tests point at a tempdir instead of the
/// developer's real XDG state directory.
fn init_with_log_dir(dir: &Path) -> anyhow::Result<WorkerGuard> {
    fs::create_dir_all(dir)
        .with_context(|| format!("failed to create log directory {}", dir.display()))?;
    let (writer, guard) = build_file_writer(dir).with_context(|| {
        format!(
            "failed to open the rotating log file under {}",
            dir.display()
        )
    })?;

    let rust_log = env::var("RUST_LOG").ok();
    let subscriber = build_subscriber(rust_log.as_deref(), writer);
    subscriber
        .try_init()
        .context("a tracing subscriber is already installed for this process")?;

    install_panic_hook();

    tracing::info!(
        log_dir = %dir.display(),
        version = env!("CARGO_PKG_VERSION"),
        "pg-schema starting",
    );

    Ok(guard)
}

/// Wires the process-wide `tracing` subscriber: compact `INFO`+ to stderr,
/// verbose `DEBUG`+ (with span context) to a daily-rotating file under the
/// XDG state directory, both overridden per-module by `RUST_LOG`
/// (logging-errors.md "Output and configuration"). Installs the panic
/// hook. Call exactly once, at process startup, from `main()` — the
/// composition root; `crates/core` and the adapters stay pure and only
/// ever call the `tracing` macros (ADR-003 purity gate).
///
/// Returns the file writer's [`WorkerGuard`]; the caller must keep it alive
/// for the life of the process (see [`build_file_writer`]).
pub fn init() -> anyhow::Result<WorkerGuard> {
    let dir = log_dir()
        .context("could not resolve a log directory: neither XDG_STATE_HOME nor HOME is set")?;
    init_with_log_dir(&dir)
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use tracing_subscriber::prelude::*;

    use super::*;

    #[test]
    fn resolve_log_dir_prefers_xdg_state_home_when_set() {
        let dir = resolve_log_dir(Some("/custom/state"), Some("/home/dev"));
        assert_eq!(dir, Some(PathBuf::from("/custom/state/pg-schema/logs")));
    }

    #[test]
    fn resolve_log_dir_falls_back_to_home_dot_local_state() {
        let dir = resolve_log_dir(None, Some("/home/dev"));
        assert_eq!(
            dir,
            Some(PathBuf::from("/home/dev/.local/state/pg-schema/logs")),
        );
    }

    #[test]
    fn resolve_log_dir_treats_empty_xdg_state_home_as_unset() {
        let dir = resolve_log_dir(Some(""), Some("/home/dev"));
        assert_eq!(
            dir,
            Some(PathBuf::from("/home/dev/.local/state/pg-schema/logs")),
        );
    }

    #[test]
    fn resolve_log_dir_returns_none_without_xdg_state_home_or_home() {
        assert_eq!(resolve_log_dir(None, None), None);
        assert_eq!(resolve_log_dir(Some(""), Some("")), None);
    }

    #[test]
    fn build_env_filter_defaults_when_rust_log_unset() {
        let filter = build_env_filter(None, "info");
        assert_eq!(filter.to_string(), "info");
    }

    #[test]
    fn build_env_filter_defaults_when_rust_log_blank() {
        let filter = build_env_filter(Some("   "), "debug");
        assert_eq!(filter.to_string(), "debug");
    }

    #[test]
    fn build_env_filter_uses_rust_log_when_set() {
        let filter = build_env_filter(Some("warn"), "info");
        assert_eq!(filter.to_string(), "warn");
    }

    #[test]
    fn build_file_writer_creates_log_directory_and_writes_daily_file() {
        use std::io::Write as _;

        let tmp = tempfile::tempdir().unwrap();
        let log_dir = tmp.path().join("nested").join("logs");
        assert!(!log_dir.exists());

        let (mut writer, guard) = build_file_writer(&log_dir).unwrap();
        writer
            .write_all(b"hello from the rolling appender\n")
            .unwrap();
        drop(guard); // Bounded wait until the worker thread flushes.

        assert!(log_dir.is_dir());
        let entries: Vec<_> = std::fs::read_dir(&log_dir).unwrap().collect();
        assert_eq!(entries.len(), 1, "expected exactly one rotated log file");
        let contents = std::fs::read_to_string(entries[0].as_ref().unwrap().path()).unwrap();
        assert!(contents.contains("hello from the rolling appender"));
    }

    /// An in-process `Write`r so a subscriber under test can be asserted
    /// against without touching the filesystem or stdio. Cloning shares the
    /// same backing buffer, which is what `MakeWriter`'s blanket impl over
    /// `Fn() -> W` needs (each call site clones the closure's captured
    /// buffer to hand the layer a fresh `Write` handle).
    #[derive(Clone, Default)]
    struct SharedBuffer(Arc<Mutex<Vec<u8>>>);

    impl SharedBuffer {
        fn contents(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }
    }

    impl io::Write for SharedBuffer {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn stderr_default_filters_debug_but_file_default_keeps_it() {
        let stderr_buf = SharedBuffer::default();
        let file_buf = SharedBuffer::default();

        let stderr_layer = tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer({
                let buf = stderr_buf.clone();
                move || buf.clone()
            })
            .with_filter(build_env_filter(None, DEFAULT_STDERR_DIRECTIVE));

        let file_layer = tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer({
                let buf = file_buf.clone();
                move || buf.clone()
            })
            .with_filter(build_env_filter(None, DEFAULT_FILE_DIRECTIVE));

        let subscriber = tracing_subscriber::registry()
            .with(stderr_layer)
            .with(file_layer);

        tracing::subscriber::with_default(subscriber, || {
            tracing::debug!("debug detail");
            tracing::info!("lifecycle milestone");
        });

        assert!(
            !stderr_buf.contents().contains("debug detail"),
            "stderr layer must default to INFO and above"
        );
        assert!(stderr_buf.contents().contains("lifecycle milestone"));

        assert!(
            file_buf.contents().contains("debug detail"),
            "file layer must default to DEBUG and above"
        );
        assert!(file_buf.contents().contains("lifecycle milestone"));
    }

    #[test]
    fn install_panic_hook_logs_an_error_event_and_still_calls_the_previous_hook() {
        let buf = SharedBuffer::default();
        let layer = tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer({
                let buf = buf.clone();
                move || buf.clone()
            });
        let subscriber = tracing_subscriber::registry().with(layer);

        // `std::panic::set_hook` replaces the current hook outright (it
        // does not chain), so this test must save whatever was installed
        // before it (the real default hook, or libtest's own) and put it
        // back once done — otherwise, under the `cargo test` shared-process
        // runner (still valid per TESTING.md), any later test in the same
        // binary that panics loses its normal diagnostic output.
        let original_hook = std::panic::take_hook();

        static PREVIOUS_HOOK_RAN: AtomicBool = AtomicBool::new(false);
        std::panic::set_hook(Box::new(|_| {
            PREVIOUS_HOOK_RAN.store(true, Ordering::SeqCst);
        }));

        install_panic_hook();

        tracing::subscriber::with_default(subscriber, || {
            let result = std::panic::catch_unwind(|| panic!("boom"));
            assert!(result.is_err());
        });

        std::panic::set_hook(original_hook);

        assert!(buf.contents().contains("panic"));
        assert!(buf.contents().contains("boom"));
        assert!(PREVIOUS_HOOK_RAN.load(Ordering::SeqCst));
    }

    /// The only test in this crate exercising the real global-subscriber
    /// install path (`try_init`), which can succeed exactly once per
    /// process. Do not add a second test calling `init_with_log_dir`/
    /// `init` in this binary's test harness, or one of the two calls will
    /// return an error under `cargo test`'s shared-process model
    /// (`cargo-nextest`, TESTING.md's primary runner, isolates each test
    /// into its own process, so it would only surface under the `cargo
    /// test` fallback).
    #[test]
    fn init_with_log_dir_wires_a_working_subscriber_and_creates_the_log_file() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("logs");

        // `init_with_log_dir` calls `install_panic_hook`, which replaces
        // the process-wide panic hook; save/restore it around the call for
        // the same reason as the panic-hook test above.
        let original_hook = std::panic::take_hook();
        let guard = init_with_log_dir(&dir).unwrap();
        tracing::info!("post-init smoke event");
        drop(guard);
        std::panic::set_hook(original_hook);

        assert!(dir.is_dir());
        let entries: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
        assert_eq!(entries.len(), 1);
        let contents = std::fs::read_to_string(entries[0].as_ref().unwrap().path()).unwrap();
        assert!(contents.contains("post-init smoke event"));
        assert!(contents.contains("pg-schema starting"));
    }
}
