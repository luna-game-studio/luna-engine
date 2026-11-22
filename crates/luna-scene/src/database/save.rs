#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;
use std::path::PathBuf;

use luna_app::{App, CapError};
use luna_ecs::{Entity, Registry};
use luna_platform::Assets;

use super::{
    Database, publish_new, read, read_error, resolved_entry, tree_revisions, write_temporary,
};
use crate::index::{self, fnv1a_128};

/// The target and file version checked before preparing an edit.
pub(crate) struct PreparedSave<'path> {
    path: &'path str,
    tree: Option<Entity>,
    before: Option<Vec<u8>>,
    no_replace: bool,
}

impl PreparedSave<'_> {
    pub(crate) fn before(&self) -> Option<&[u8]> {
        self.before.as_deref()
    }
}

impl Database {
    /// Checks the current file against the tree's revision and any explicit hash.
    pub(crate) fn prepare_save<'path>(
        &self,
        registry: &Registry,
        path: &'path str,
        tree: Option<Entity>,
        expected_hash: Option<u128>,
        no_replace: bool,
    ) -> Result<PreparedSave<'path>, CapError> {
        let before = self.read_existing(path)?;
        let target = before.as_ref().and_then(|_| self.revision_path(path));
        let paths = target.as_deref().into_iter().chain(std::iter::once(path));
        let revision = paths.clone().find_map(|p| self.revisions.get(p));
        let tree_hash = tree.and_then(|e| {
            let revisions = tree_revisions(registry, e);
            paths
                .clone()
                .find_map(|p| revisions.get(p).copied())
                .or_else(|| {
                    // Older snapshots may have recorded only the alias they were loaded through.
                    let file = self.canonical_file(path)?;
                    revisions.iter().find_map(|(p, &h)| {
                        (self.canonical_file(p).as_ref() == Some(&file)).then_some(h)
                    })
                })
        });
        let missing_tree_hash = tree_hash.is_none()
            && tree.is_some_and(|e| revision.is_some_and(|r| r.trees.contains(&e)));
        let base = tree_hash
            .or(expected_hash)
            .or_else(|| revision.map(|r| r.hash));
        let actual = before.as_deref().map(fnv1a_128);
        if missing_tree_hash
            || base.is_some_and(|h| actual != Some(h))
            || expected_hash.is_some_and(|h| actual != Some(h))
        {
            return Err(changed_on_disk(path, tree.is_some()));
        }
        if no_replace && before.is_some() {
            return Err(CapError::Conflict(format!("`{path}` already exists")));
        }
        Ok(PreparedSave {
            path,
            tree,
            before,
            no_replace,
        })
    }

    fn read_existing(&self, path: &str) -> Result<Option<Vec<u8>>, CapError> {
        if cfg!(target_arch = "wasm32") {
            return Err(CapError::Failed("no project files in the browser".into()));
        }
        match read(&self.root, path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(CapError::NotFound(_)) => Ok(None),
            Err(err) => Err(err),
        }
    }

    pub(crate) fn finish_save(
        &mut self,
        app: &mut App,
        save: PreparedSave<'_>,
        bytes: &[u8],
    ) -> Result<(), CapError> {
        let PreparedSave {
            path,
            tree,
            before,
            no_replace,
        } = save;
        let before = before.as_deref();
        // Keep the lock on a separate file so revision reads and renames work on every native OS.
        #[cfg(not(target_arch = "wasm32"))]
        let _commit_lock = {
            let file = Path::new(&self.root).join(".luna-cache/save.lock");
            let locking = |e| CapError::Failed(format!("locking project files for `{path}`: {e}"));
            std::fs::create_dir_all(file.parent().unwrap()).map_err(locking)?;
            let lock = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(file)
                .map_err(locking)?;
            lock.lock().map_err(locking)?;
            lock
        };
        let written = before != Some(bytes);
        let conflict = || changed_on_disk(path, tree.is_some());
        let check = || {
            if self.read_existing(path)?.as_deref() == before {
                Ok(())
            } else {
                Err(conflict())
            }
        };
        if written {
            let file = PathBuf::from(Assets::new(&self.root).resolve(path).map_err(read_error)?);
            let writing = |e| CapError::Failed(format!("writing `{path}`: {e}"));
            let target = if file.is_symlink() {
                file.canonicalize().map_err(writing)?
            } else {
                file.clone()
            };
            let permissions = if before.is_some() {
                let original = std::fs::OpenOptions::new()
                    .write(true)
                    .open(&target)
                    .map_err(writing)?;
                Some(original.metadata().map_err(writing)?.permissions())
            } else {
                None
            };
            let staged = write_temporary(&target, bytes).map_err(writing)?;
            let result = (|| {
                if let Some(permissions) = permissions {
                    std::fs::set_permissions(&staged, permissions).map_err(writing)?;
                }
                if target != file && file.canonicalize().ok().as_ref() != Some(&target) {
                    return Err(conflict());
                }
                check()?;
                let file = resolved_entry(&target);
                let stamp = index::stat(&staged);
                if no_replace {
                    publish_new(&staged, &target).map_err(|e| {
                        if e.kind() == std::io::ErrorKind::AlreadyExists {
                            conflict()
                        } else {
                            writing(e)
                        }
                    })?;
                } else {
                    std::fs::rename(&staged, &target).map_err(writing)?;
                }
                Ok(file.zip(stamp))
            })();
            if result.is_err() {
                let _ = std::fs::remove_file(staged);
            }
            if let Some((file, stamp)) = result? {
                self.written.insert(file, stamp);
            }
        } else {
            check()?;
        }
        self.remember_file(&mut app.registry, path, tree, fnv1a_128(bytes));
        self.refresh(path);
        self.save_index();
        if written {
            app.report_file_save(path);
        }
        Ok(())
    }
}

fn changed_on_disk(path: &str, scene: bool) -> CapError {
    let reload = if scene {
        "Use `scene.load` to reload the tree or wait for `luna.assets.watch` to reload a watched asset, then reapply your changes. If you supplied `expected_hash`, read the new `hash` with `asset.get`."
    } else {
        "Read the file again with `asset.get`, reapply your changes, and pass its `hash` as `expected_hash`."
    };
    CapError::Conflict(format!("`{path}` changed on disk. {reload}"))
}
