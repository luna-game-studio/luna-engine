//! Observe project files and report disk changes after the affected assets reload.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

use luna_ecs::Registry;

use super::{Database, FileStat, Shared, find, load_file, lock, resolved_entry, stat_of};
use crate::assets::{ASSETS, Asset, AssetSettings};
use crate::import::import;

/// The system `luna.assets.watch`: every `AssetSettings.watch_ms` milliseconds (natively; 0
/// turns it off), it looks at the size and time of the files behind the loaded assets and
/// imports again, or reads again in place, each asset whose files changed; a stub waits until
/// it loads again.
pub(crate) fn watch(registry: &mut Registry, db: &Shared) {
    let settings = registry.find_singleton(ASSETS);
    let ms = settings
        .and_then(|s| registry.get::<AssetSettings>(s))
        .map_or(0, |s| s.watch_ms);
    if ms == 0 || cfg!(target_arch = "wasm32") {
        return;
    }
    // Files change on the wall clock; nothing here runs in the simulation.
    #[allow(clippy::disallowed_methods)]
    let now = Instant::now();
    let (changed, mut scenes) = {
        let mut d = lock(db);
        if d.next_watch.is_some_and(|t| now < t) {
            return;
        }
        d.next_watch = Some(now + Duration::from_millis(ms.into()));
        let root = &d.root;
        let changed = d
            .watched
            .iter()
            .filter_map(|(&id, w)| {
                let files: BTreeMap<_, _> = w
                    .files
                    .iter()
                    .filter_map(|(file, loaded)| {
                        let observed = stat_of(root, file);
                        (observed != *loaded).then(|| (file.clone(), observed))
                    })
                    .collect();
                (!files.is_empty()).then(|| (id, w.path.clone(), files))
            })
            .collect::<Vec<_>>();
        (changed, d.scene_changes(registry))
    };
    for (id, path, mut files) in changed {
        // A stub's files are read when it loads again.
        let found = find(registry, id);
        let stub = found
            .and_then(|e| registry.get::<Asset>(e))
            .map(|a| a.state);
        if stub == Some(Asset::UNLOADED) {
            continue;
        }
        let (remapped, is_source) = {
            let d = lock(db);
            (d.remapped.contains_key(&id), d.is_source(&path))
        };
        let done = match (is_source, found) {
            // Its files are its remap's: it shows that payload again.
            (_, Some(e)) if remapped => super::reload_remap(registry, db, id, e),
            (_, None) if remapped => {
                lock(db).watched.remove(&id);
                Ok(())
            }
            (true, _) => import(registry, db, &path, None, None, false)
                .map(|_| ())
                .map_err(|e| e.to_string()),
            (false, Some(e)) => load_file(registry, db, &path, Some(e)).map(|_| ()),
            (false, None) => {
                lock(db).watched.remove(&id);
                Ok(())
            }
        };
        if let Err(e) = done {
            log::error!("luna.assets: `{path}` changed and did not load again: {e}");
            // Tried once per change, not every interval.
            if let Some(w) = lock(db).watched.get_mut(&id) {
                for (file, loaded) in &mut w.files {
                    if let Some(observed) = files.get(file) {
                        *loaded = *observed;
                    }
                }
            }
        } else if found.is_some() || (is_source && !remapped) {
            let mut d = lock(db);
            for (file, observed) in &mut files {
                scenes.remove(file);
                let loaded = d
                    .watched
                    .get(&id)
                    .and_then(|w| w.files.iter().find(|(candidate, _)| candidate == file));
                if let Some((_, stamp)) = loaded {
                    *observed = *stamp;
                }
            }
            report_changes(registry, &mut d, files, Some(&path));
        }
    }
    report_changes(registry, &mut lock(db), scenes, None);
}

fn report_changes(
    registry: &mut Registry,
    db: &mut Database,
    files: BTreeMap<String, Option<FileStat>>,
    asset: Option<&str>,
) {
    for (file, observed) in files {
        if !db.was_saved(&file, observed) {
            luna_app::report_file_change(registry, &file, "disk", asset);
        }
    }
}

impl Database {
    fn scene_changes(&mut self, registry: &Registry) -> BTreeMap<String, Option<FileStat>> {
        let mut changed = BTreeMap::new();
        let revisions = &self.revisions;
        let root = &self.root;
        self.scene_files.retain(|path, known| {
            let live = revisions
                .get(path)
                .is_some_and(|r| r.trees.iter().any(|&tree| registry.contains(tree)));
            if live {
                let observed = stat_of(root, path);
                if std::mem::replace(known, observed) != observed {
                    changed.insert(path.clone(), observed);
                }
            }
            live
        });
        changed
    }

    fn was_saved(&mut self, path: &str, observed: Option<FileStat>) -> bool {
        let file = Path::new(&self.root).join(path);
        let target = file.canonicalize().ok().or_else(|| resolved_entry(&file));
        let Some(target) = target else {
            return false;
        };
        let std::collections::hash_map::Entry::Occupied(saved) = self.written.entry(target) else {
            return false;
        };
        if Some(*saved.get()) == observed {
            return true;
        }
        saved.remove();
        false
    }
}
