// Compiles `src/qobject_variant.rs`'s tiny `#[cxx_qt::bridge]` (no
// `#[qobject]`s of its own — just a QObject-to-QVariant FFI helper the
// composition root needs, see that module's doc). `ui`'s own `build.rs`
// already registers and compiles the `PgSchema.ConnectionManagement` QML
// module and links Qt into this binary transitively (Cargo propagates a
// dependency's build-script `cargo:rustc-link-*` directives to the final
// binary) — this crate's own build only has this one extra bridge file to
// process, no QML module of its own to register.
use cxx_qt_build::CxxQtBuilder;

fn main() {
    // Same GCC 16 / Qt 6 header diagnostic silenced in `crates/ui/build.rs`
    // (`-Wsfinae-incomplete`, tripped by Qt's own qchar.h, not this crate's
    // code) — see that file's comment for the full rationale.
    unsafe {
        CxxQtBuilder::new()
            .file("src/qobject_variant.rs")
            .cc_builder(|cc| {
                cc.flag_if_supported("-Wno-sfinae-incomplete");
            })
            .build();
    }
}
