// Compiles `src/qobject_variant.rs`'s and `src/locale_change_filter.rs`'s
// tiny `#[cxx_qt::bridge]` modules (no `#[qobject]`s of their own — just
// FFI helpers the composition root needs: `qobject_variant.rs` wraps a
// QObject in a QVariant, `locale_change_filter.rs` installs the
// `QEvent::LocaleChange` event filter, task 11 of `specs/i18n/tasks.md` —
// see each module's own doc). `ui`'s own `build.rs` already registers and
// compiles the `PgSchema.ConnectionManagement` QML module and links Qt into
// this binary transitively (Cargo propagates a dependency's build-script
// `cargo:rustc-link-*` directives to the final binary) — this crate's own
// build only has these extra bridge files to process, no QML module of its
// own to register.
use cxx_qt_build::CxxQtBuilder;

fn main() {
    // Same GCC 16 / Qt 6 header diagnostic silenced in `crates/ui/build.rs`
    // (`-Wsfinae-incomplete`, tripped by Qt's own qchar.h, not this crate's
    // code) — see that file's comment for the full rationale.
    unsafe {
        CxxQtBuilder::new()
            .files(["src/qobject_variant.rs", "src/locale_change_filter.rs"])
            .cc_builder(|cc| {
                cc.flag_if_supported("-Wno-sfinae-incomplete");
            })
            .build();
    }
}
