//! Private manifest-last transaction recovery.

use super::{SaveProjectError, write_file_atomically};
use pg_schema_core::project::{LAYOUT_FILE_PATH, MANIFEST_FILE_NAME, ProjectFileSet};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::{fs, io};

type Failure = (PathBuf, io::Error);

pub(super) fn save_error((path, source): Failure) -> SaveProjectError {
    SaveProjectError::WriteTemp { path, source }
}

pub(crate) fn lock(dir: &Path) -> Result<fs::File, Failure> {
    let file = fs::File::open(dir).map_err(|source| (dir.to_path_buf(), source))?;
    file.lock().map_err(|source| (dir.to_path_buf(), source))?;
    Ok(file)
}

const PREPARING: &str = ".pg-schema-save-preparing";
const PENDING: &str = ".pg-schema-save-pending";
const JOURNAL: &str = "journal.json";

// Manifest inode, then destination paths with their original bytes (None
// means absent). Only adapter-produced canonical destination paths are valid.
type Journal = (u64, Vec<(String, Option<Vec<u8>>)>);

fn at<T>(path: &Path, result: io::Result<T>) -> Result<T, Failure> {
    result.map_err(|source| (path.to_path_buf(), source))
}

fn sync_dir(path: &Path) -> Result<(), Failure> {
    at(path, fs::File::open(path).and_then(|file| file.sync_all()))
}

fn remove_preparing(dir: &Path) -> Result<(), Failure> {
    let path = dir.join(PREPARING);
    match fs::remove_dir_all(&path) {
        Ok(()) => sync_dir(dir),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err((path, error)),
    }
}

fn retire(dir: &Path) -> Result<(), Failure> {
    let pending = dir.join(PENDING);
    at(&pending, fs::rename(&pending, dir.join(PREPARING)))?;
    sync_dir(dir)?;
    remove_preparing(dir)
}

fn valid_destination(path: &str) -> bool {
    if matches!(path, MANIFEST_FILE_NAME | LAYOUT_FILE_PATH) {
        return true;
    }
    let parts: Vec<_> = Path::new(path).components().collect();
    matches!(parts.as_slice(), [std::path::Component::Normal(parent), std::path::Component::Normal(file)]
        if *parent == "schemas" && file.to_str().is_some_and(|name| name.ends_with(".json")))
}

/// Check every managed subtree before cleanup or restoration. In particular,
/// lexical journal validation alone cannot contain `schemas/hr.json` when
/// `schemas` is a symlink. External tools must honor the directory lock or
/// refrain from concurrent edits, as required by the project-file contract.
fn validate_storage_paths(dir: &Path) -> Result<(), Failure> {
    for relative in [
        "schemas",
        LAYOUT_FILE_PATH,
        MANIFEST_FILE_NAME,
        PREPARING,
        PENDING,
    ] {
        validate_tree(&dir.join(relative))?;
    }
    Ok(())
}

fn validate_tree(path: &Path) -> Result<(), Failure> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err((path.to_path_buf(), error)),
    };
    if metadata.file_type().is_symlink() {
        return Err((
            path.to_path_buf(),
            io::Error::new(
                io::ErrorKind::InvalidData,
                "project storage path is a symbolic link",
            ),
        ));
    }
    if metadata.is_dir() {
        for entry in at(path, fs::read_dir(path))? {
            validate_tree(&at(path, entry)?.path())?;
        }
    }
    Ok(())
}

pub(crate) fn recover(dir: &Path) -> Result<(), Failure> {
    validate_storage_paths(dir)?;
    remove_preparing(dir)?;
    let pending = dir.join(PENDING);
    let journal_path = pending.join(JOURNAL);
    let contents = match fs::read(&journal_path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound && !pending.exists() => return Ok(()),
        Err(error) => return Err((journal_path, error)),
    };
    let (manifest_inode, originals): Journal =
        serde_json::from_slice(&contents).map_err(|error| {
            (
                journal_path.clone(),
                io::Error::new(io::ErrorKind::InvalidData, error),
            )
        })?;
    let mut paths = std::collections::HashSet::new();
    if originals.last().map(|(path, _)| path.as_str()) != Some(MANIFEST_FILE_NAME)
        || originals
            .iter()
            .any(|(path, _)| !valid_destination(path) || !paths.insert(path))
    {
        return Err((
            journal_path,
            io::Error::new(io::ErrorKind::InvalidData, "invalid recovery destinations"),
        ));
    }
    let manifest = dir.join(MANIFEST_FILE_NAME);
    let committed = match fs::metadata(&manifest) {
        Ok(metadata) => metadata.ino() == manifest_inode,
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err((manifest, error)),
    };
    if !committed {
        for (index, (path, original)) in originals.iter().enumerate() {
            let destination = dir.join(path);
            match original {
                Some(bytes) => {
                    let staged = pending.join(format!("restore-{index}"));
                    write_file_atomically(&staged, bytes).map_err(io_failure)?;
                    at(&destination, fs::rename(&staged, &destination))?;
                }
                None => match fs::remove_file(&destination) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err((destination, error)),
                },
            }
            sync_dir(
                destination
                    .parent()
                    .expect("canonical destination has a parent"),
            )?;
            checkpoint("restore", path);
        }
    }
    retire(dir)
}

fn io_failure(error: SaveProjectError) -> Failure {
    match error {
        SaveProjectError::CreateDir { path, source }
        | SaveProjectError::WriteTemp { path, source }
        | SaveProjectError::Fsync { path, source } => (path, source),
        SaveProjectError::Rename { to, source, .. } => (to, source),
    }
}

pub(super) fn save(dir: &Path, set: &ProjectFileSet) -> Result<(), SaveProjectError> {
    let mut files: Vec<(&str, &[u8])> = set
        .schemas()
        .iter()
        .map(|schema| (schema.path(), schema.contents().as_bytes()))
        .collect();
    files.push((LAYOUT_FILE_PATH, set.layout().as_bytes()));
    files.push((MANIFEST_FILE_NAME, set.manifest().as_bytes()));
    let mut originals = Vec::new();
    // Preflight all destinations before publishing a transaction. In
    // particular, an externally damaged destination must not advance peers.
    for (path, _) in &files {
        let destination = dir.join(path);
        let parent = destination
            .parent()
            .expect("canonical destination has a parent");
        fs::create_dir_all(parent).map_err(|source| SaveProjectError::CreateDir {
            path: parent.to_path_buf(),
            source,
        })?;
        let original = match fs::read(&destination) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) if error.kind() == io::ErrorKind::IsADirectory => {
                return Err(SaveProjectError::Rename {
                    from: dir.join(PREPARING),
                    to: destination,
                    source: error,
                });
            }
            Err(error) => return Err(save_error((destination, error))),
        };
        originals.push(((*path).to_string(), original));
    }
    let preparing = dir.join(PREPARING);
    fs::create_dir(&preparing).map_err(|source| SaveProjectError::WriteTemp {
        path: preparing.clone(),
        source,
    })?;
    let result = (|| {
        for (index, (_, bytes)) in files.iter().enumerate() {
            write_file_atomically(&preparing.join(index.to_string()), bytes)?;
        }
        let manifest_stage = preparing.join((files.len() - 1).to_string());
        let inode = at(&manifest_stage, fs::metadata(&manifest_stage))
            .map_err(save_error)?
            .ino();
        let journal: Journal = (inode, originals);
        let bytes = serde_json::to_vec(&journal)
            .expect("journal contains only strings, byte vectors, and integers");
        write_file_atomically(&preparing.join(JOURNAL), &bytes)?;
        sync_dir(&preparing).map_err(save_error)?;
        let pending = dir.join(PENDING);
        fs::rename(&preparing, &pending).map_err(|source| SaveProjectError::Rename {
            from: preparing.clone(),
            to: pending.clone(),
            source,
        })?;
        sync_dir(dir).map_err(save_error)?;
        checkpoint("replace", "journal");
        for (index, (path, _)) in files.iter().enumerate() {
            let from = pending.join(index.to_string());
            let to = dir.join(path);
            fs::rename(&from, &to).map_err(|source| SaveProjectError::Rename {
                from,
                to: to.clone(),
                source,
            })?;
            sync_dir(to.parent().expect("canonical destination has a parent"))
                .map_err(save_error)?;
            checkpoint("replace", path);
        }
        retire(dir).map_err(save_error)
    })();
    if result.is_err() {
        // A failed rollback keeps its journal for the next load/save.
        // Preserve the original failing operation's typed error.
        if let Err((path, source)) = recover(dir) {
            tracing::error!(path = %path.display(), source = %source, "project rollback failed; recovery journal retained");
        }
    }
    result
}

#[cfg(not(test))]
fn checkpoint(_phase: &str, _path: &str) {}

#[cfg(test)]
thread_local! { static INTERRUPT: std::cell::RefCell<Option<(String, String)>> = const { std::cell::RefCell::new(None) }; }

#[cfg(test)]
thread_local! { static BLOCK_DESTINATION: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) }; }

#[cfg(test)]
pub(super) fn block_after_journal(path: PathBuf) {
    BLOCK_DESTINATION.with(|destination| *destination.borrow_mut() = Some(path));
}

#[cfg(test)]
fn checkpoint(phase: &str, path: &str) {
    if phase == "replace" && path == "journal" {
        BLOCK_DESTINATION.with(|destination| {
            if let Some(destination) = destination.borrow_mut().take() {
                fs::remove_file(&destination).unwrap();
                fs::create_dir(&destination).unwrap();
            }
        });
    }
    INTERRUPT.with(|hook| {
        if hook
            .borrow()
            .as_ref()
            .is_some_and(|(p, f)| p == phase && f == path)
        {
            panic!("interrupted {phase} after {path}");
        }
    });
}

#[cfg(test)]
pub(super) struct Interruption;

#[cfg(test)]
impl Drop for Interruption {
    fn drop(&mut self) {
        INTERRUPT.with(|hook| *hook.borrow_mut() = None);
    }
}

#[cfg(test)]
pub(super) fn interrupt_after_replacement(path: &str) -> Interruption {
    INTERRUPT.with(|hook| *hook.borrow_mut() = Some(("replace".into(), path.into())));
    Interruption
}

#[cfg(test)]
pub(super) fn interrupt_during_recovery_after_restoring(path: &str) -> Interruption {
    INTERRUPT.with(|hook| *hook.borrow_mut() = Some(("restore".into(), path.into())));
    Interruption
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use tempfile::tempdir;

    #[test]
    fn recovery_rejects_a_symlinked_schema_parent_before_restoring_any_file() {
        for original in [Some(b"old schema".to_vec()), None] {
            let dir = tempdir().unwrap();
            let outside = tempdir().unwrap();
            let target = outside.path().join("hr.json");
            fs::write(&target, "external bytes").unwrap();
            symlink(outside.path(), dir.path().join("schemas")).unwrap();
            let pending = dir.path().join(PENDING);
            fs::create_dir(&pending).unwrap();
            let journal: Journal = (
                0,
                vec![
                    ("schemas/hr.json".into(), original),
                    (MANIFEST_FILE_NAME.into(), None),
                ],
            );
            fs::write(pending.join(JOURNAL), serde_json::to_vec(&journal).unwrap()).unwrap();
            // Cleanup itself must not run before all containment checks.
            fs::create_dir(dir.path().join(PREPARING)).unwrap();
            fs::write(dir.path().join(PREPARING).join("retained"), "retain").unwrap();

            let result = recover(dir.path());

            assert!(result.is_err(), "recovery must reject an escaping parent");
            assert_eq!(fs::read_to_string(&target).unwrap(), "external bytes");
            assert!(dir.path().join(PREPARING).join("retained").exists());
            assert!(pending.join(JOURNAL).exists());
        }
    }

    #[test]
    fn recovery_rejects_symlinked_private_directories_and_journal() {
        for relative in [
            PREPARING.to_string(),
            PENDING.to_string(),
            format!("{PENDING}/{JOURNAL}"),
        ] {
            let dir = tempdir().unwrap();
            let outside = tempdir().unwrap();
            let sentinel = outside.path().join("sentinel");
            fs::write(&sentinel, "external bytes").unwrap();
            let link = dir.path().join(relative);
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            symlink(outside.path(), &link).unwrap();

            let result = recover(dir.path());

            assert!(result.is_err(), "private symlink must be refused: {link:?}");
            assert!(link.is_symlink());
            assert_eq!(fs::read_to_string(&sentinel).unwrap(), "external bytes");
        }
    }
}
