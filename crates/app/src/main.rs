//! Process entry point: a thin wrapper over [`app::bootstrap::bootstrap`],
//! the composition root's own testable seam
//! (`specs/reverse-engineering/tasks.md` task 23). See
//! `app::bootstrap`'s own module doc for the full startup-sequence
//! rationale — everything this binary used to do inline now lives there,
//! reachable from `crates/app/tests/` the same way it is reachable here.
//!
//! This function performs exactly the one step [`app::bootstrap::bootstrap`]
//! deliberately excludes: the blocking `QGuiApplication::exec()` call
//! (Wayland-only, ADR-013 -- no platform override is ever set anywhere in
//! this crate).

fn main() -> anyhow::Result<()> {
    let mut bootstrap = app::bootstrap::bootstrap()?;
    bootstrap.app.pin_mut().exec();
    Ok(())
}
