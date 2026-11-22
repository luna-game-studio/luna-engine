//! The asset database of `luna.assets`: the project root, its [`Index`], the importers, and
//! the asset entities loaded from it by id. Code that holds only the Registry reaches it through
//! [`find`], [`find_path`], [`load_asset`] and [`load_path`].

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use luna_app::{App, CapError, ModuleCache};
use luna_ecs::{Entity, Prefab, Registry};
use luna_platform::{AssetError, Assets};

use luna_data::{Diagnostic, Item, Reference};
#[cfg(not(target_arch = "wasm32"))]
use luna_data::{Table, Value};

use crate::asset_ref::AssetRef;
use crate::assets::{ASSETS, Asset, REMAPS_BLOB};
use crate::index::{self, INDEX_FILE, Index, fnv1a_128};
use crate::pack::{Pack, Packed};
use crate::residency::{self, AssetResidency};
use crate::scene::{AssetId, load_into, resolve_refs, root_of, spawn_tree};

/// What `luna.assets` knows about its project.
#[derive(Default)]
pub(crate) struct Database {
    /// The project root: a directory natively, a URL prefix in the browser.
    pub root: String,
    pub index: Index,
    /// The index from the previous session, kept while startup repairs are deferred.
    pub startup_index: Option<Index>,
    /// Data file extensions declared by loaded modules and their contracts.
    pub data_kinds: BTreeSet<String>,
    /// Sources imported without a description file (in the browser, or below a root that is no
    /// directory), by id: their paths.
    pub imported: BTreeMap<u64, String>,
    /// The asset entities loaded or imported, by id.
    loaded: HashMap<u64, Entity>,
    /// The registered importers, in registration order; the last one of an extension is its
    /// default.
    pub importers: Vec<Importer>,
    /// The parts each import replaced with `use`, by the import's id: part path and asset.
    pub used: HashMap<u64, Vec<(String, AssetRef)>>,
    /// The files behind each loaded asset, by id, with their size and time when it loaded.
    pub watched: HashMap<u64, Watched>,
    /// Files read into live scene trees, which keep their own state.
    scene_files: HashMap<String, Option<FileStat>>,
    /// The file versions known from successful loads and saves, by project-relative path.
    revisions: HashMap<String, FileRevision>,
    /// Size and modification time of files this database wrote, by their physical path.
    written: HashMap<PathBuf, FileStat>,
    /// When the watch system looks at the files next.
    pub next_watch: Option<std::time::Instant>,
    /// The mounted packs, oldest first: a later one wins for the same id or path, and every
    /// one over the project's files.
    pub mounts: Vec<Pack>,
    /// The project's model (`luna.project`, or a pack's `luna.json`), `when` tables kept.
    pub project: Option<Item>,
    /// The file name and model of the package being cooked: its `[importer."…"]` tables
    /// replace the project's.
    pub package: Option<(String, Item)>,
    /// The string tables compiled into the enabled static modules: module, path
    /// (`strings/zh-CN.strings`) and JSON.
    pub strings: Vec<(String, &'static str, &'static str)>,
    /// API tables declared by static modules, which have no manifest files to scan.
    pub static_apis: BTreeMap<String, luna_app::Apis>,
    /// By owner, what gives the characters a language is drawn with beyond its tables' text.
    pub characters: Vec<(String, DrawnCharacters)>,
    /// What reads the project when a game starts, asked about the one a cook writes.
    pub project_check: Option<ProjectCheck>,
    /// The sources being imported, each an `asset` dependency of the one before it.
    importing: Vec<String>,
    /// What the residency sweeps did, and what the next one needs.
    pub residency: residency::Counters,
    /// The loaded assets that hold another asset's payload, a remap's: id to that asset's id.
    pub remapped: HashMap<u64, u64>,
    /// Counts the changes of what ids and paths name: scans, refreshes, mounts.
    pub revision: u64,
    /// The English reference entries of the enabled modules' components, by full name, which
    /// describe their schemas.
    pub component_docs: BTreeMap<String, luna_app::DocEntry>,
    /// The schema of the project file's `[project]` table.
    #[cfg(not(target_arch = "wasm32"))]
    pub project_schema: Option<serde_json::Value>,
    /// The schemas no longer match the modules: the next frame writes them again.
    pub schemas_stale: bool,
}

/// An importer registered with `luna.assets.importer.v2`.
#[derive(Clone)]
pub(crate) struct Importer {
    /// Lowercase, without the dot.
    pub extension: String,
    pub table: String,
    pub version: u32,
    /// The full name of its settings component.
    pub settings: Option<String>,
}

impl Importer {
    /// The importer's name in files: its table's name without the `.v<n>` suffix.
    pub(crate) fn name(&self) -> &str {
        match self.table.rsplit_once(".v") {
            Some((name, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => name,
            _ => &self.table,
        }
    }
}

/// The files an asset was made from: what to import or read again when one changes.
pub(crate) struct Watched {
    /// The asset's path: a source, or an entity file.
    pub path: String,
    /// Each file with its size and modification time then; none for a file that was missing.
    pub files: Vec<(String, Option<FileStat>)>,
    /// For an import, the key of the cache entry it loaded under and its description's entries,
    /// which a reload takes while the files are as they were.
    pub cached: Option<(u128, Vec<Item>)>,
}

pub(crate) type FileStat = (u64, u64);

#[derive(Default)]
struct FileRevision {
    hash: u128,
    trees: BTreeSet<Entity>,
}

/// The file versions of a tree, restored with the tree by a Registry snapshot.
pub(crate) const TREE_REVISIONS_BLOB: &str = "luna-scene::tree_revisions";

fn tree_revisions(registry: &Registry, tree: Entity) -> BTreeMap<String, u128> {
    registry
        .blob_id(TREE_REVISIONS_BLOB)
        .and_then(|id| registry.blob(tree, id))
        .and_then(|bytes| serde_json::from_slice(bytes).ok())
        .unwrap_or_default()
}

fn revise_tree(
    registry: &mut Registry,
    tree: Entity,
    revise: impl FnOnce(&mut BTreeMap<String, u128>),
) {
    let mut revisions = tree_revisions(registry, tree);
    revise(&mut revisions);
    let blob = registry.register_blob(TREE_REVISIONS_BLOB);
    if revisions.is_empty() {
        registry.remove_blob(tree, blob);
    } else {
        registry.set_blob(tree, blob, serde_json::to_vec(&revisions).unwrap());
    }
}

pub(crate) type Shared = Arc<Mutex<Database>>;

static DATABASE: ModuleCache<Mutex<Database>> = ModuleCache::new();

/// Makes `db` the database of `registry`; its owner is the module's capabilities and entries.
pub(crate) fn publish(registry: &Registry, db: &Shared) {
    DATABASE.set(registry, db);
}

pub(crate) fn get(registry: &Registry) -> Option<Shared> {
    DATABASE.get(registry)
}

pub(crate) fn lock(db: &Shared) -> MutexGuard<'_, Database> {
    db.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One import in progress: its source is among those being imported until this drops.
pub(crate) struct Importing<'a>(&'a Shared);

impl Drop for Importing<'_> {
    fn drop(&mut self) {
        // Imports nest, so the innermost is the one ending.
        lock(self.0).importing.pop();
    }
}

/// Records that `path` is being imported until the returned value drops, unless it already
/// is: then its dependencies form a cycle, which the error names.
pub(crate) fn enter_import<'a>(db: &'a Shared, path: &str) -> Result<Importing<'a>, CapError> {
    let mut d = lock(db);
    if let Some(at) = d.importing.iter().position(|p| p == path) {
        let mut cycle = d.importing[at..].to_vec();
        cycle.push(path.to_string());
        return Err(CapError::InvalidArgs(format!(
            "the asset dependencies of `{path}` form a cycle: {}",
            cycle.join(" -> ")
        )));
    }
    d.importing.push(path.to_string());
    Ok(Importing(db))
}

impl Database {
    /// The entity the id names, if what was loaded for it still carries that [`AssetId`]: an
    /// entity that was despawned or given another id is not in it.
    pub(crate) fn loaded_entity(&self, registry: &Registry, id: u64) -> Option<Entity> {
        let e = *self.loaded.get(&id)?;
        (registry.get::<AssetId>(e).map(|a| a.id) == Some(id)).then_some(e)
    }

    /// Counts `e` as the asset entity of `id` from now on.
    pub(crate) fn record_loaded(&mut self, id: u64, e: Entity) {
        self.loaded.insert(id, e);
    }

    /// Counts no entity as the asset `id`.
    pub(crate) fn forget_loaded(&mut self, id: u64) {
        self.loaded.remove(&id);
    }

    /// The path of the asset with id `id`.
    pub(crate) fn path_of(&self, id: u64) -> Option<&str> {
        let mounted = self.mounts.iter().rev().find_map(|p| p.get(id));
        let imported = || self.imported.get(&id).map(String::as_str);
        let found = mounted.map(|e| e.path).or_else(|| self.index.path(id));
        found.or_else(imported)
    }

    /// The id of the asset at `path`.
    pub(crate) fn id_of(&self, path: &str) -> Option<u64> {
        let mounted = self.mounts.iter().rev().find_map(|p| p.get_path(path));
        if let Some(e) = mounted {
            return (e.id != 0).then_some(e.id);
        }
        let imported = || self.imported.iter().find(|i| i.1 == path).map(|i| *i.0);
        self.index.id(path, &self.data_kinds).or_else(imported)
    }

    /// Whether the payload asset `id` holds can be read back after it is unloaded, its remap's
    /// while it shows one: a mount holds it, or its source was a file of the project when it
    /// loaded (the files watched are the remap's then).
    pub(crate) fn reloadable(&self, id: u64) -> bool {
        let from = self.remapped.get(&id).copied().unwrap_or(id);
        let source = self.watched.get(&id).and_then(|w| w.files.first());
        self.mounts.iter().any(|p| p.get(from).is_some()) || source.is_some_and(|f| f.1.is_some())
    }

    /// The newest mount holding asset `id`: a clone of its handle, so the entry is read where
    /// the pack holds it, after the lock is released.
    pub(crate) fn mounted(&self, id: u64) -> Option<Pack> {
        self.mounts
            .iter()
            .rev()
            .find(|p| p.get(id).is_some())
            .cloned()
    }

    /// The newest mounted entry at `path`: its id (0 for a raw or text file) and bytes (an
    /// asset's binary scene).
    pub(crate) fn mounted_path(&self, path: &str) -> Option<(u64, Vec<u8>)> {
        let e = self.mounts.iter().rev().find_map(|p| p.get_path(path))?;
        Some((e.id, e.data.to_vec()))
    }

    /// Scans the project again, repairing files and writing the index outside project startup.
    pub(crate) fn scan(&mut self) -> index::Scan {
        self.scan_from(None)
    }

    /// Completes repairs now that project modules have declared their file extensions.
    pub(crate) fn finish_startup_scan(&mut self) {
        if let Some(before_startup) = self.startup_index.take() {
            self.scan_from(Some(&before_startup));
        }
    }

    fn scan_from(&mut self, repair_from: Option<&Index>) -> index::Scan {
        if cfg!(target_arch = "wasm32") {
            return index::Scan::default();
        }
        let root = Path::new(&self.root);
        let saved = if self.index.files().is_empty()
            && let Ok(text) = std::fs::read_to_string(root.join(INDEX_FILE))
        {
            Some(Index::parse(&text, &self.data_kinds))
        } else {
            None
        };
        let previous = saved.as_ref().unwrap_or(&self.index);
        let mut scan = index::scan(root, previous, &self.data_kinds);
        if self.startup_index.is_none() {
            scan.repairs = index::repair(
                root,
                repair_from.unwrap_or(previous),
                &mut scan.index,
                &self.data_kinds,
            );
        } else if let (Some(before_startup), Some(saved)) = (&mut self.startup_index, saved) {
            *before_startup = saved;
        }
        scan.index.rebuild_ids(&self.data_kinds);
        self.revision += 1;
        for r in scan.repairs.iter().chain(&scan.retired) {
            log::warn!("luna.assets: {r}");
        }
        self.index = scan.index.clone();
        self.save_index();
        scan
    }

    /// Writes the index below the root, under a temporary name first, when the root exists.
    pub(crate) fn save_index(&self) {
        if self.startup_index.is_some() || !self.has_files() {
            return;
        }
        let file = Path::new(&self.root).join(INDEX_FILE);
        if let Err(e) = write_whole(&file, self.index.text().as_bytes()) {
            log::warn!("luna.assets: writing {}: {e}", file.display());
        }
    }

    /// Whether the project is a directory this process writes generated files to: natively,
    /// when the root exists.
    pub(crate) fn has_files(&self) -> bool {
        !cfg!(target_arch = "wasm32") && Path::new(&self.root).is_dir()
    }

    /// The importer files name `name`.
    pub(crate) fn importer_named(&self, name: &str) -> Option<&Importer> {
        self.importers.iter().rev().find(|i| i.name() == name)
    }

    /// The importer of new descriptions of sources with extension `ext`.
    pub(crate) fn importer_of(&self, ext: &str) -> Option<&Importer> {
        self.importers.iter().rev().find(|i| i.extension == ext)
    }

    pub(crate) fn file_kind<'p>(&self, path: &'p str) -> Option<&'p str> {
        index::kind_for(path, &self.data_kinds)
    }

    pub(crate) fn is_source(&self, path: &str) -> bool {
        index::is_source(path, &self.data_kinds)
    }

    /// A loaded import whose file or active remap would change classification.
    pub(crate) fn loaded_import_of_kind(&self, registry: &Registry, kind: &str) -> Option<&str> {
        if self.data_kinds.contains(kind) {
            return None;
        }
        let import = registry.symbol("import")?.0;
        self.loaded.keys().find_map(|&id| {
            let asset = self.loaded_entity(registry, id)?;
            if registry.get::<Asset>(asset)?.kind != import {
                return None;
            }
            let paths = [
                self.index.path(id),
                self.imported.get(&id).map(String::as_str),
                self.watched.get(&id).map(|w| w.path.as_str()),
            ];
            paths
                .into_iter()
                .flatten()
                .find(|p| index::kind_of_name(p) == Some(kind))
        })
    }

    /// Restores the descriptions needed during startup and records references to duplicated ids.
    pub(crate) fn prepare_startup_imports<'a>(
        &mut self,
        references: impl Iterator<Item = &'a str>,
    ) -> BTreeMap<&'a str, Option<u64>> {
        let Some(previous) = &self.startup_index else {
            return BTreeMap::new();
        };
        let wanted: Vec<_> = references
            .filter_map(|reference| {
                let Reference::Asset { path, id, .. } = Reference::parse(reference).ok()? else {
                    return None;
                };
                Some((reference, normalize(&path).ok()?, id.map(|id| id.bits())))
            })
            .collect();
        if wanted.is_empty() {
            return BTreeMap::new();
        }
        let repairs = index::repair_descriptions(
            Path::new(&self.root),
            previous,
            &mut self.index,
            &self.data_kinds,
            |path, id| {
                let extension = crate::import::extension(path);
                wanted.iter().any(|(_, p, i)| p == path || *i == Some(id))
                    && self.importers.iter().any(|i| i.extension == extension)
            },
        );
        if !repairs.is_empty() {
            self.index.rebuild_ids(&self.data_kinds);
            self.revision += 1;
            for repair in repairs {
                log::warn!("luna.assets: {repair}");
            }
        }
        wanted
            .into_iter()
            .filter_map(|(reference, path, id)| {
                let at_path = self.id_of(&path);
                let actual = id.filter(|&id| self.path_of(id).is_some()).or(at_path)?;
                let duplicate = self.index.has_duplicate_id(actual, &self.data_kinds);
                // Follow the path when it named a claimant of the old id.
                let has_matching_path = at_path == Some(actual) && self.index.get(&path).is_some();
                duplicate.then_some((reference, id.filter(|_| !has_matching_path)))
            })
            .collect()
    }

    /// Reclassifies existing files when modules or contracts change their declared kinds.
    pub(crate) fn set_data_kinds(&mut self, kinds: BTreeSet<String>) {
        if self.data_kinds == kinds {
            return;
        }
        let previous_imports = self.imported.len();
        self.imported
            .retain(|_, path| index::kind_for(path, &kinds).is_none());
        self.revision += u64::from(self.imported.len() != previous_imports);
        let previous = std::mem::replace(&mut self.data_kinds, kinds);
        if let Some(repairs) = index::reclassify(
            Path::new(&self.root),
            &mut self.index,
            &previous,
            &self.data_kinds,
            self.startup_index.is_none(),
        ) {
            for repair in repairs {
                log::warn!("luna.assets: {repair}");
            }
            self.revision += 1;
            self.save_index();
        }
    }

    /// Reads `path` again into the index after a tool wrote, moved or removed it.
    pub(crate) fn refresh(&mut self, path: &str) {
        index::refresh(
            Path::new(&self.root),
            path,
            &mut self.index,
            &self.data_kinds,
        );
        self.revision += 1;
    }

    pub(crate) fn remember_file(
        &mut self,
        registry: &mut Registry,
        path: &str,
        tree: Option<Entity>,
        hash: u128,
    ) {
        let target = self.revision_path(path);
        let paths = std::iter::once(path).chain(target.as_deref().filter(|&p| p != path));
        for path in paths.clone() {
            let revision = self.revisions.entry(path.to_string()).or_default();
            revision.hash = hash;
            if let Some(tree) = tree {
                revision.trees.retain(|&e| registry.contains(e));
                revision.trees.insert(tree);
            }
        }
        if let Some(tree) = tree {
            revise_tree(registry, tree, |r| {
                r.extend(paths.map(|p| (p.to_string(), hash)));
            });
        }
    }

    fn canonical_file(&self, path: &str) -> Option<PathBuf> {
        let file = Assets::new(&self.root).resolve(path).ok()?;
        Path::new(&file).canonicalize().ok()
    }

    /// Keeps the real file's name in revision records even when it was opened through an alias.
    fn revision_path(&self, path: &str) -> Option<String> {
        let root = if self.root.is_empty() {
            "."
        } else {
            &self.root
        };
        let root = Path::new(root).canonicalize().ok()?;
        let file = self.canonical_file(path)?;
        let relative = file.strip_prefix(root).ok()?;
        let names: Option<Vec<_>> = relative.iter().map(|part| part.to_str()).collect();
        Some(names?.join("/"))
    }

    pub(crate) fn remember_scene(
        &mut self,
        registry: &mut Registry,
        path: &str,
        tree: Entity,
        hash: u128,
        stat: Option<FileStat>,
    ) {
        self.remember_file(registry, path, Some(tree), hash);
        self.scene_files.entry(path.to_string()).or_insert(stat);
    }

    pub(crate) fn scene_changes(
        &mut self,
        registry: &Registry,
    ) -> BTreeMap<String, Option<FileStat>> {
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

    pub(crate) fn was_saved(&mut self, path: &str, observed: Option<FileStat>) -> bool {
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

    pub(crate) fn file_moved(&mut self, registry: &mut Registry, from: &str, to: &str) {
        let root = Path::new(&self.root);
        if let Some(file) = resolved_entry(&root.join(from))
            && let Some(stamp) = self.written.remove(&file)
            && let Some(target) = resolved_entry(&root.join(to))
        {
            self.written.insert(target, stamp);
        }
        if let Some(mut revision) = self.revisions.remove(from) {
            revision.trees.retain(|&e| registry.contains(e));
            for &tree in &revision.trees {
                revise_tree(registry, tree, |r| {
                    if let Some(hash) = r.remove(from) {
                        r.insert(to.to_string(), hash);
                    }
                });
            }
            self.revisions.insert(to.to_string(), revision);
        }
        for watched in self.watched.values_mut() {
            if watched.path == from {
                watched.path = to.to_string();
            }
            for (path, _) in &mut watched.files {
                if path == from {
                    *path = to.to_string();
                }
            }
        }
        if let Some(stamp) = self.scene_files.remove(from) {
            self.scene_files.insert(to.to_string(), stamp);
        }
        self.refresh(from);
        self.refresh(to);
    }

    pub(crate) fn file_removed(&mut self, registry: &mut Registry, path: &str) {
        if let Some(file) = resolved_entry(&Path::new(&self.root).join(path)) {
            self.written.remove(&file);
        }
        self.scene_files.remove(path);
        if let Some(revision) = self.revisions.remove(path) {
            for tree in revision.trees {
                if registry.contains(tree) {
                    revise_tree(registry, tree, |r| {
                        r.remove(path);
                    });
                }
            }
        }
        self.refresh(path);
    }

    /// The disk document a save may edit. Use the tree's own revision when it has one.
    pub(crate) fn read_for_save(
        &self,
        registry: &Registry,
        path: &str,
        tree: Option<Entity>,
        expected_hash: Option<u128>,
    ) -> Result<Option<Vec<u8>>, CapError> {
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
        Ok(before)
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
        path: &str,
        tree: Option<Entity>,
        before: Option<&[u8]>,
        bytes: &[u8],
        no_replace: bool,
    ) -> Result<(), CapError> {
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

/// The file name in its resolved parent, including when the file is new or just moved.
fn resolved_entry(file: &Path) -> Option<PathBuf> {
    let parent = file.parent()?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    Some(parent.canonicalize().ok()?.join(file.file_name()?))
}

fn changed_on_disk(path: &str, scene: bool) -> CapError {
    let reload = if scene {
        "Use `scene.load` to reload the tree or wait for `luna.assets.watch` to reload a watched asset, then reapply your changes. If you supplied `expected_hash`, read the new `hash` with `asset.get`."
    } else {
        "Read the file again with `asset.get`, reapply your changes, and pass its `hash` as `expected_hash`."
    };
    CapError::Conflict(format!("`{path}` changed on disk. {reload}"))
}

pub(crate) const FILE_HASH_PATTERN: &str = "^[0-9a-fA-F]{32}$";

pub(crate) fn expected_hash(value: &serde_json::Value) -> Result<Option<u128>, CapError> {
    if value.is_null() {
        return Ok(None);
    }
    value
        .as_str()
        .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(|s| u128::from_str_radix(s, 16).ok())
        .map(Some)
        .ok_or_else(|| {
            CapError::InvalidArgs("`expected_hash` must be a 32-digit hex string".into())
        })
}

/// Writes `file` under a temporary name in its directory and renames it into place, so a crash
/// never leaves half of it; makes the directory.
pub(crate) fn write_whole(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let temp = write_temporary(file, bytes)?;
    std::fs::rename(&temp, file)
}

/// Publishes the complete staged bytes only if the destination name is free.
fn publish_new(staged: &Path, file: &Path) -> std::io::Result<()> {
    let result = std::fs::hard_link(staged, file);
    let _ = std::fs::remove_file(staged);
    result
}

fn write_temporary(file: &Path, bytes: &[u8]) -> std::io::Result<PathBuf> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let temp = file.with_file_name(format!("{name}.{}.{n}.tmp", std::process::id()));
    std::fs::create_dir_all(file.parent().unwrap())?;
    let mut staged = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = staged.write_all(bytes);
    drop(staged);
    result.inspect_err(|_| {
        let _ = std::fs::remove_file(&temp);
    })?;
    Ok(temp)
}

/// `path` as one path of the project: `/`-separated, without `.` segments; INVALID when it
/// leaves the root.
pub(crate) fn normalize(path: &str) -> Result<String, CapError> {
    Assets::new("").resolve(path).map_err(read_error)
}

pub(crate) fn read_error(e: AssetError) -> CapError {
    match e {
        AssetError::InvalidPath(_) => CapError::InvalidArgs(e.to_string()),
        AssetError::NotFound(_) => CapError::NotFound(e.to_string()),
        _ => CapError::Failed(e.to_string()),
    }
}

/// The bytes of `path` below `root`.
pub(crate) fn read(root: &str, path: &str) -> Result<Vec<u8>, CapError> {
    match Assets::new(root).read_bytes(path).poll() {
        Some(result) => result.map_err(read_error),
        // shortcut: browser reads are fetches that finish after this call returns; pass `bytes`
        // there until loads run in a system that waits for them.
        None => Err(CapError::Failed(format!(
            "reading `{path}` finishes later in the browser; pass its bytes"
        ))),
    }
}

/// Writes `bytes` as `path` below `root`, making its directories. FAILED in the browser.
pub(crate) fn write(root: &str, path: &str, bytes: &[u8]) -> Result<(), CapError> {
    if cfg!(target_arch = "wasm32") {
        return Err(CapError::Failed("no project files in the browser".into()));
    }
    let file = Assets::new(root).resolve(path).map_err(read_error)?;
    let file = Path::new(&file);
    std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")))
        .and_then(|_| std::fs::write(file, bytes))
        .map_err(|e| CapError::Failed(format!("writing `{path}`: {e}")))
}

/// Writes a file below the native project's asset root, creating its directories.
pub fn write_project_file(
    registry: &Registry,
    path: &str,
    bytes: &[u8],
    no_replace: bool,
) -> Result<(), CapError> {
    let path = normalize(path)?;
    let db = get(registry).ok_or_else(|| CapError::Failed("luna.assets is not loaded".into()))?;
    let root = {
        let db = lock(&db);
        if !db.has_files() {
            return Err(CapError::Failed(
                "the project has no writable asset directory".into(),
            ));
        }
        db.root.clone()
    };
    let file = Path::new(&root).join(&path);
    let writing = |e| CapError::Failed(format!("writing `{path}`: {e}"));
    if no_replace {
        let staged = write_temporary(&file, bytes).map_err(writing)?;
        publish_new(&staged, &file).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                CapError::Conflict(format!("`{path}` already exists"))
            } else {
                writing(e)
            }
        })
    } else {
        write_whole(&file, bytes).map_err(writing)
    }
}

/// The asset entity with id `id`, if loaded or imported.
pub fn find(registry: &Registry, id: u64) -> Option<Entity> {
    let db = get(registry)?;
    lock(&db).loaded_entity(registry, id)
}

/// The asset entity of the file at `path` (relative to the project root), if loaded or
/// imported.
pub fn find_path(registry: &Registry, path: &str) -> Option<Entity> {
    let path = normalize(path).ok()?;
    let id = lock(&get(registry)?).id_of(&path)?;
    find(registry, id)
}

/// Whether the project holds an asset with `id` or a file at `path`, whether or not it loads:
/// the difference between "no such asset" and "it failed to load". A file counts whatever is in
/// it, so one too broken to give an id is still known.
pub fn known(registry: &Registry, id: Option<u64>, path: &str) -> bool {
    let Some(db) = get(registry) else {
        return false;
    };
    let db = lock(&db);
    let file = |path: &str| {
        db.index.get(path).is_some()
            || db.mounts.iter().any(|p| p.get_path(path).is_some())
            || db.id_of(path).is_some()
    };
    id.is_some_and(|id| db.path_of(id).is_some()) || normalize(path).is_ok_and(|p| file(&p))
}

/// An asset a reference names: its id, its path, and its kind (`import` for a source).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedAsset {
    pub id: u64,
    pub path: String,
    pub kind: String,
}

/// The asset reference `reference` (`@path#id`, `@path`) names in the project of `registry`,
/// through the index and the mounted packs; an id names it over a path. An error says why it
/// names none.
pub fn named_asset(registry: &Registry, reference: &str) -> Result<NamedAsset, String> {
    let none = || format!("{reference} names no asset of the project");
    let Ok(Reference::Asset { path, id, .. }) = Reference::parse(reference) else {
        return Err(format!("{reference} is no asset reference; write @path#id"));
    };
    let db = get(registry).ok_or("luna.assets is not loaded")?;
    let d = lock(&db);
    let id = match id {
        Some(id) => id.bits(),
        None => (normalize(&path).ok())
            .and_then(|p| d.id_of(&p))
            .ok_or_else(none)?,
    };
    let path = d.path_of(id).ok_or_else(none)?.to_string();
    let kind = match d.mounts.iter().rev().find_map(|p| p.get(id)) {
        Some(e) => e.kind.to_string(),
        None if d.is_source(&path) => "import".to_string(),
        None => d
            .index
            .get(&path)
            .map_or_else(String::new, |e| e.kind.clone()),
    };
    Ok(NamedAsset { id, path, kind })
}

/// The importer of source `path` (`luna.render_import.image`), named by its description or
/// extension. For an import in a mounted pack, uses the extension's registered importer.
pub fn importer_name(registry: &Registry, path: &str) -> Option<String> {
    let db = get(registry)?;
    crate::import::importer_name(registry, &db, &normalize(path).ok()?)
}

/// A number that changes whenever the ids and paths of the project's assets may have: a scan, a
/// file a tool wrote, a pack mounted. 0 while `luna.assets` is not loaded.
pub fn index_revision(registry: &Registry) -> u64 {
    get(registry).map_or(0, |db| lock(&db).revision)
}

/// The asset whose payload asset `id` loads with: the active language's remap of it
/// ([`REMAPS_BLOB`]), else itself.
pub(crate) fn remap_of(registry: &Registry, id: u64) -> u64 {
    let blob = luna_app::state_blob(registry, ASSETS, REMAPS_BLOB).unwrap_or_default();
    let records = blob.as_chunks::<16>().0;
    let word = |b: &[u8]| u64::from_le_bytes(b.try_into().unwrap());
    match records.binary_search_by_key(&id, |r| word(&r[..8])) {
        Ok(i) => word(&records[i][8..]),
        Err(_) => id,
    }
}

/// The path in the project of the asset with id `id`.
pub fn asset_path(registry: &Registry, id: u64) -> Option<String> {
    Some(lock(&get(registry)?).path_of(id)?.to_string())
}

/// The asset that replaced part `part` of the import with id `id` (`use` in its description),
/// with the rest of the part path below it.
pub(crate) fn used(registry: &Registry, id: u64, part: &str) -> Option<AssetRef> {
    let db = get(registry)?;
    let db = lock(&db);
    db.used.get(&id)?.iter().find_map(|(p, to)| {
        let rest = part.strip_prefix(p.as_str())?;
        let rest = match rest.strip_prefix('/') {
            Some(r) => r,
            None if rest.is_empty() => "",
            None => return None,
        };
        let part = [to.part.as_str(), rest]
            .iter()
            .filter(|s| !s.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join("/");
        Some(AssetRef { part, ..to.clone() })
    })
}

/// Any entity holding `AssetId` `id`, prefab or not.
pub(crate) fn held(registry: &mut Registry, id: u64) -> Option<Entity> {
    let mut found = None;
    registry
        .query::<(Entity, &AssetId)>()
        .for_each(registry, |(e, a)| {
            found = found.or((a.id == id).then_some(e))
        });
    registry
        .query::<(Entity, &AssetId, &Prefab)>()
        .for_each(registry, |(e, a, _)| {
            found = found.or((a.id == id).then_some(e))
        });
    found
}

/// The entity holding asset `id`: the one counted as loaded, else any entity holding that
/// `AssetId`, which counts as loaded from now on.
fn holder(registry: &mut Registry, id: u64) -> Option<Entity> {
    if let Some(e) = find(registry, id) {
        return Some(e);
    }
    let e = held(registry, id)?;
    if let Some(db) = get(registry) {
        lock(&db).record_loaded(id, e);
    }
    Some(e)
}

/// Resolves the references of the new asset `id` of file `path`, whose entities are `loaded`
/// below `root`. It counts as loaded first, so files that reference each other load; when a
/// reference fails it is forgotten and its entities are despawned.
fn resolve_new(
    registry: &mut Registry,
    db: &Shared,
    id: u64,
    root: Entity,
    loaded: &[Entity],
    path: &str,
) -> Result<Entity, String> {
    lock(db).record_loaded(id, root);
    let resolved = resolve_refs(registry, loaded, &mut |w, id, hint| load_asset(w, id, hint));
    if let Err(e) = resolved {
        lock(db).forget_loaded(id);
        for &e in loaded {
            registry.despawn(e);
        }
        return Err(format!("{path}: {e}"));
    }
    Ok(root)
}

fn id_text(id: u64) -> String {
    AssetId { id }.to_string()
}

/// The asset with id `id`: the entity already holding it, else the file the index names for
/// it, loaded (an entity file, recursively through its references) or imported (a source).
/// An id the index does not know falls back to the file at the path hint `hint`, with a
/// warning; its asset may have another id.
pub fn load_asset(registry: &mut Registry, id: u64, hint: &str) -> Result<Entity, String> {
    if let Some(e) = holder(registry, id) {
        return resident(registry, id, e);
    }
    let Some(db) = get(registry) else {
        return Err(format!("no entity holds the asset id {}", id_text(id)));
    };
    let from = remap_of(registry, id);
    if from != id {
        return load_remapped(registry, &db, id, from, None);
    }
    let pack = lock(&db).mounted(id);
    if let Some(entry) = pack.as_ref().and_then(|p| p.get(id)) {
        return load_mounted(registry, &db, entry);
    }
    let path = lock(&db).path_of(id).map(str::to_string);
    match path {
        Some(path) => load_path(registry, &path),
        None if !hint.is_empty() => {
            log::warn!(
                "luna.assets: no file has the id {}; loading `{hint}`, the reference's path",
                id_text(id)
            );
            load_path(registry, hint)
        }
        None => Err(format!("no file of the project has the id {}", id_text(id))),
    }
}

/// The asset of the file at `path` (relative to the project root): an entity file is read and
/// loaded once, a scene as a prefab, a data kind live; a source, or its description, is
/// imported.
pub fn load_path(registry: &mut Registry, path: &str) -> Result<Entity, String> {
    let path = normalize(path).map_err(|e| e.to_string())?;
    let db = get(registry).ok_or("luna.assets is not loaded")?;
    let (id, kind) = {
        let d = lock(&db);
        (d.id_of(&path), d.file_kind(&path))
    };
    if let Some(id) = id
        && remap_of(registry, id) != id
    {
        return load_asset(registry, id, &path);
    }
    if let Some(id) = id
        && let Some(e) = holder(registry, id)
    {
        return resident(registry, id, e);
    }
    let pack = id.and_then(|id| lock(&db).mounted(id));
    if let Some(entry) = pack.as_ref().zip(id).and_then(|(p, id)| p.get(id)) {
        return load_mounted(registry, &db, entry);
    }
    if kind == Some("import") {
        return load_path(
            registry,
            path.strip_suffix(crate::import::DESCRIPTION).unwrap(),
        );
    }
    let source = kind.is_none() && !index::ignored(&path) && !index::is_table(&path);
    if source {
        return crate::import::import(registry, &db, &path, None, None, false)
            .map(|(e, _)| e)
            .map_err(|e| e.to_string());
    }
    load_file(registry, &db, &path, None)
}

/// The id of the asset at `path` in the project of `registry` (its index, a mounted pack, or
/// what was imported without a description).
pub(crate) fn id_by_path(registry: &Registry, path: &str) -> Option<u64> {
    let path = normalize(path).ok()?;
    lock(&get(registry)?).id_of(&path)
}

/// Loads the assets the `from` and `use` keys of `tables` name ([`load_asset`], or
/// [`load_path`] for a path-only reference); one that loads nothing is logged, and the reader
/// reports it.
pub(crate) fn load_named<'t>(registry: &mut Registry, tables: impl IntoIterator<Item = &'t Item>) {
    for t in tables.into_iter().filter_map(Item::as_table) {
        for key in ["from", "use"] {
            let Some(Ok(Reference::Asset { path, id, .. })) =
                t.get(key).and_then(Item::as_str).map(Reference::parse)
            else {
                continue;
            };
            let loaded = match id {
                Some(id) => load_asset(registry, id.bits(), &path),
                None => load_path(registry, &path),
            };
            if let Err(m) = loaded {
                log::warn!("luna.assets: {m}");
            }
        }
    }
}

/// The binary scene of entity file `file` ([`crate::read_scene`] with the Registry's codecs):
/// the assets its `from` and `use` keys name are loaded first ([`load_asset`]), so composition
/// finds them. A reference that loads nothing is reported by the reader.
pub(crate) fn read_doc(registry: &mut Registry, file: &Item) -> Result<Vec<u8>, Vec<Diagnostic>> {
    let top = file.as_table();
    let kind_table = top.and_then(|t| t.iter().find(|(k, _)| k.name != "entity").map(|e| e.1));
    let entries = match top.and_then(|t| t.get("entity")).map(|e| &e.value) {
        Some(luna_data::Value::Array(a)) => &a[..],
        _ => &[],
    };
    load_named(registry, kind_table.into_iter().chain(entries));
    let by_id = crate::scene::assets_by_id(registry);
    let codecs = crate::api::codecs(registry);
    let registry: &Registry = registry;
    let find = |id| find(registry, id).or_else(|| by_id.get(&id).copied());
    crate::text::read_scene(registry, file, &codecs, &find)
}

/// TOML text as the model. The browser reads no TOML: entity files reach it as binary scenes
/// in packs.
pub(crate) fn parse_toml(text: &str) -> Result<Item, Vec<Diagnostic>> {
    #[cfg(not(target_arch = "wasm32"))]
    return luna_data::toml::parse(text);
    #[cfg(target_arch = "wasm32")]
    {
        let _ = text;
        Err(vec![Diagnostic::new(
            luna_data::Pos::NONE,
            "the browser reads no TOML; entity files reach it as binary scenes in packs",
        )])
    }
}

/// Entity file `path` as the model, its kind table checked against the kind its name gives;
/// every error as `path:line:col: message`.
pub(crate) fn read_entity_file(path: &str, text: &str) -> Result<(String, Item), String> {
    let lines = |errors: Vec<Diagnostic>| {
        let lines: Vec<String> = errors.iter().map(|e| format!("{path}:{e}")).collect();
        lines.join("\n")
    };
    let kind = entity_kind(path).map_err(|e| e.to_string())?;
    let file = parse_toml(text).map_err(lines)?;
    index::check_kind(&kind, &file).map_err(|e| lines(vec![e]))?;
    Ok((kind, file))
}

/// Reads entity file `path` as the asset its header's id names: spawned, or with `into` read
/// again into that asset's tree in place ([`load_into`]); tagged `Prefab` for a `scene`, live
/// for a data kind. A new asset counts as loaded before its references are resolved, so files
/// that reference each other load.
pub(crate) fn load_file(
    registry: &mut Registry,
    db: &Shared,
    path: &str,
    into: Option<Entity>,
) -> Result<Entity, String> {
    let root_dir = lock(db).root.clone();
    let stat = stat_of(&root_dir, path);
    let bytes = read(&root_dir, path).map_err(|e| e.to_string())?;
    let (kind, file) = read_entity_file(path, &String::from_utf8_lossy(&bytes))?;
    let scene = read_doc(registry, &file).map_err(|errors| {
        let lines: Vec<String> = errors.iter().map(|e| format!("{path}:{e}")).collect();
        lines.join("\n")
    })?;
    let mut resolve = |w: &mut Registry, id: u64, hint: &str| load_asset(w, id, hint);
    let (root, loaded) = match into {
        Some(target) => {
            let (all, _) = load_into(registry, target, &scene, &mut resolve)
                .map_err(|e| format!("{path}: {e}"))?;
            (target, all)
        }
        None => {
            let loaded = spawn_tree(registry, &scene).map_err(|e| e.to_string())?;
            (
                root_of(registry, &loaded).map_err(|e| e.to_string())?,
                loaded,
            )
        }
    };
    let despawn = |registry: &mut Registry| {
        for &e in &loaded {
            registry.despawn(e);
        }
    };
    let Some(id) = registry.get::<AssetId>(root).map(|a| a.id) else {
        despawn(registry);
        return Err(format!("`{path}` has no `id`, so it is no asset"));
    };
    let hash = fnv1a_128(&bytes);
    let asset = Asset {
        kind: registry.intern(&kind).0,
        importer: u32::MAX,
        key: [96, 64, 32, 0].map(|s| (hash >> s) as u32),
        state: Asset::READY,
        ..Asset::default()
    };
    registry.insert(root, (asset,));
    if kind == "scene" {
        for &e in &loaded {
            registry.insert(e, (Prefab {},));
        }
    }
    if into.is_none() {
        resolve_new(registry, db, id, root, &loaded, path)?;
    }
    let mut d = lock(db);
    d.watched.insert(
        id,
        Watched {
            path: path.to_string(),
            files: vec![(path.to_string(), stat)],
            cached: None,
        },
    );
    d.remember_file(registry, path, Some(root), hash);
    Ok(root)
}

/// Loads a mounted asset entry as that asset, as [`load_file`] loads a file: spawned with its
/// `AssetId` and an `Asset` (an import's entry holds its own), tagged `Prefab` for a `scene`,
/// counted as loaded, then its references resolved.
fn load_mounted(registry: &mut Registry, db: &Shared, entry: Packed) -> Result<Entity, String> {
    let Packed { id, kind, path, .. } = entry;
    let loaded = spawn_tree(registry, entry.data).map_err(|e| format!("{path}: {e}"))?;
    let root = root_of(registry, &loaded).map_err(|e| format!("{path}: {e}"))?;
    if registry.get::<Asset>(root).is_none() {
        let asset = Asset {
            kind: registry.intern(kind).0,
            importer: u32::MAX,
            state: Asset::READY,
            ..Asset::default()
        };
        registry.insert(root, (asset,));
    }
    registry.insert(root, (AssetId { id },));
    if kind == "scene" {
        for &e in &loaded {
            registry.insert(e, (Prefab {},));
        }
    }
    let root = resolve_new(registry, db, id, root, &loaded, path)?;
    // Its own payload, whatever an entity despawned before held.
    lock(db).remapped.remove(&id);
    if kind == "import" {
        let brought: BTreeSet<_> = (loaded.iter())
            .flat_map(|&e| registry.blobs_of(e).map(|(b, _)| b))
            .collect();
        residency::loaded(registry, db, root, &brought);
    }
    Ok(root)
}

/// `e`, the entity of asset `id`, with its payload: a stub is reloaded first.
fn resident(registry: &mut Registry, id: u64, e: Entity) -> Result<Entity, String> {
    let stub = registry.get::<Asset>(e).map(|a| a.state) == Some(Asset::UNLOADED);
    match get(registry) {
        Some(db) if stub => reload(registry, &db, id, e),
        _ => Ok(e),
    }
}

/// Loads asset `id` with the payload of asset `from`, its remap, from the newest mount holding
/// `from` or through `from`'s import: into `into` in place, else into a new entity. Either way
/// the entity is asset `id`, and nothing that names it changes.
fn load_remapped(
    registry: &mut Registry,
    db: &Shared,
    id: u64,
    from: u64,
    into: Option<Entity>,
) -> Result<Entity, String> {
    let pack = lock(db).mounted(from);
    let (scene, asset, watched) = match pack.as_ref().and_then(|p| p.get(from)) {
        Some(entry) => (entry.data.to_vec(), None, None),
        None => {
            let path = lock(db).path_of(from).map(str::to_string);
            let path = path.ok_or_else(|| format!("no file has the id {}", id_text(from)))?;
            let (scene, asset, watched) =
                crate::import::remapped(registry, db, &path).map_err(|e| e.to_string())?;
            (scene, Some(asset), Some(watched))
        }
    };
    let target = into.unwrap_or_else(|| registry.spawn((AssetId { id },)));
    lock(db).record_loaded(id, target);
    let loaded = load_into(registry, target, &scene, &mut |w, i, h| load_asset(w, i, h));
    let brought = match loaded {
        Ok((_, brought)) => brought,
        Err(e) => {
            if into.is_none() {
                lock(db).forget_loaded(id);
                registry.despawn(target);
            }
            return Err(format!("{}: {e}", id_text(from)));
        }
    };
    let import = registry.intern("import").0;
    let held = registry.get::<Asset>(target).copied();
    let mut asset = asset.or(held).unwrap_or(Asset {
        kind: import,
        importer: u32::MAX,
        ..Asset::default()
    });
    asset.state = Asset::READY;
    registry.insert(target, (AssetId { id }, asset));
    residency::loaded(registry, db, target, &brought);
    let mut d = lock(db);
    d.remapped.insert(id, from);
    // While it shows the remap's payload, the files watched are the remap's: a change of its
    // own source shows when it loads its own payload again.
    match watched {
        Some(w) => d.watched.insert(id, w),
        None => d.watched.remove(&id),
    };
    Ok(target)
}

/// The bytes the payload asset `id` loads with now, its remap's while the active language
/// remaps it: the newest pack entry holding it, else its import cache entry, else its source
/// file; none when no file is at hand.
pub(crate) fn payload_size(registry: &Registry, db: &Shared, id: u64) -> Option<u64> {
    let from = remap_of(registry, id);
    let d = lock(db);
    if let Some(e) = d.mounts.iter().rev().find_map(|p| p.get(from)) {
        return Some(e.data.len() as u64);
    }
    let source = || stat_of(&d.root, d.path_of(from)?).map(|s| s.0);
    crate::cache::size(&d.root, from).or_else(source)
}

/// Writes the payload of asset `id`'s remap into its entity `e` again, after the remap's files
/// changed; nothing when the active language no longer remaps it, which the reload list does.
pub(crate) fn reload_remap(
    registry: &mut Registry,
    db: &Shared,
    id: u64,
    e: Entity,
) -> Result<(), String> {
    let from = remap_of(registry, id);
    if from != id {
        load_remapped(registry, db, id, from, Some(e))?;
    }
    Ok(())
}

/// Writes the payload of asset `id` back into its entity `e`, a stub or one whose remap changed:
/// with its remap's payload ([`load_remapped`]), else its own, from the newest mount holding
/// it, else through its import ([`crate::import::reload`]: the import cache's entry while its
/// files are unchanged).
pub(crate) fn reload(
    registry: &mut Registry,
    db: &Shared,
    id: u64,
    e: Entity,
) -> Result<Entity, String> {
    let from = remap_of(registry, id);
    let pack = lock(db).mounted(id);
    match pack.as_ref().and_then(|p| p.get(id)) {
        _ if from != id => {
            load_remapped(registry, db, id, from, Some(e))?;
        }
        Some(entry) => {
            let mut resolve = |w: &mut Registry, id: u64, hint: &str| load_asset(w, id, hint);
            let (_, brought) = load_into(registry, e, entry.data, &mut resolve)
                .map_err(|err| format!("{}: {err}", entry.path))?;
            if let Some(a) = registry.get_mut::<Asset>(e) {
                a.state = Asset::READY;
            }
            residency::loaded(registry, db, e, &brought);
        }
        None => {
            let path = lock(db).path_of(id).map(str::to_string);
            let path = path.ok_or_else(|| format!("no file has the id {}", id_text(id)))?;
            crate::import::reload(registry, db, id, &path, e).map_err(|err| err.to_string())?;
        }
    }
    if from == id {
        lock(db).remapped.remove(&id);
    }
    let bytes = registry.get::<AssetResidency>(e).map_or(0, |r| r.bytes);
    let mut d = lock(db);
    d.residency.reloads += 1;
    d.residency.reload_bytes += bytes;
    Ok(e)
}

/// Mounts the pack `bytes`: from now on its entries win over the project's files and earlier
/// mounts for the same id or path. An error says why the pack was refused; nothing is loaded
/// then.
pub fn mount(
    registry: &Registry,
    bytes: impl AsRef<[u8]> + Send + Sync + 'static,
) -> Result<(), String> {
    let db = get(registry).ok_or("luna.assets is not loaded")?;
    let pack = Pack::read(bytes)?;
    let mut d = lock(&db);
    d.mounts.push(pack);
    d.revision += 1;
    Ok(())
}

/// Size and modification time of file `path` below `root`; none when it is missing, and in the
/// browser.
pub(crate) fn stat_of(root: &str, path: &str) -> Option<FileStat> {
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    index::stat(&Path::new(root).join(path))
}

/// Fills ids in an asset reference or array of references. Model saves also refresh path
/// hints. Returns whether the value changed.
pub(crate) fn refresh_reference(db: &Database, item: &mut Item, refresh_path: bool) -> bool {
    use luna_data::Value;
    match &mut item.value {
        Value::String(text) => {
            let Ok(Reference::Asset { path, id, part }) = Reference::parse(text) else {
                return false;
            };
            let Some(resolved) = id.or_else(|| {
                normalize(&path)
                    .ok()
                    .and_then(|p| db.id_of(&p))
                    .and_then(luna_data::AssetId::from_bits)
            }) else {
                return false;
            };
            let now = if refresh_path {
                db.path_of(resolved.bits()).unwrap_or(&path)
            } else {
                &path
            };
            if id == Some(resolved) && now == path {
                return false;
            }
            let Ok(reference) = Reference::asset(now, Some(resolved), part.as_deref()) else {
                return false;
            };
            *text = reference.to_string();
            true
        }
        Value::Array(items) => items.iter_mut().fold(false, |changed, item| {
            refresh_reference(db, item, refresh_path) | changed
        }),
        _ => false,
    }
}

/// The id `path` should get: the one the file it replaces has, else `wanted` unless another
/// file has it, else a new one.
pub(crate) fn choose_id(db: &Database, path: &str, old: Option<u64>, wanted: Option<u64>) -> u64 {
    let free = |id: &u64| db.path_of(*id).is_none_or(|p| p == path);
    old.or(wanted.filter(free))
        .unwrap_or_else(|| luna_data::AssetId::new_random(|b| db.path_of(b).is_some()).bits())
}

/// The id string of the kind table of entity file `file`.
fn id_of_file(file: &Item) -> Option<u64> {
    let (_, kind) = file.as_table()?.iter().find(|(k, _)| k.name != "entity")?;
    let id = kind.as_table()?.get("id")?.as_str()?;
    luna_data::AssetId::parse(id).ok().map(|i| i.bits())
}

/// Writes entity file `file` (the model of a scene or data asset) as `path`, a
/// `<name>.<kind>` of the project whose kind its kind table must have, and returns the path
/// and the id it has: the id of the file it replaces, else the model's unless another file has
/// it, else a new one. References get ids and the paths where the project has their assets now. An
/// existing file is edited: what did not change stays byte for byte, comments included; a new
/// one is written in the canonical layout.
pub(crate) fn save_entity(
    app: &mut App,
    db: &Shared,
    path: &str,
    mut file: Item,
    tree: Option<Entity>,
    expected_hash: Option<u128>,
    no_replace: bool,
) -> Result<(String, u64), CapError> {
    let path = normalize(path)?;
    let kind = entity_kind(&path)?;
    index::check_kind(&kind, &file).map_err(|e| CapError::InvalidArgs(format!("{path}:{e}")))?;
    let mut d = lock(db);
    let before = d.read_for_save(&app.registry, &path, tree, expected_hash)?;
    if no_replace && before.is_some() {
        return Err(CapError::Conflict(format!("`{path}` already exists")));
    }
    let old = before.as_deref().map(String::from_utf8_lossy);
    let old_id = old
        .as_deref()
        .and_then(|t| parse_toml(t).ok())
        .as_ref()
        .and_then(id_of_file);
    let id = choose_id(&d, &path, old_id, id_of_file(&file));
    let luna_data::Value::Table(top) = &mut file.value else {
        unreachable!("checked to be a table")
    };
    crate::text::edit_asset_fields(&app.registry, &kind, top, |_, item| {
        refresh_reference(&d, item, true);
    });
    let kind_table = top.get_mut(&kind).unwrap();
    let luna_data::Value::Table(t) = &mut kind_table.value else {
        unreachable!("checked to be a table")
    };
    // `id` goes first in the kind table.
    t.remove("id");
    let mut with_id = luna_data::Table::new();
    with_id.insert(
        "id",
        Item::new(luna_data::Value::String(AssetId { id }.to_string())),
    );
    for (k, v) in t.iter() {
        with_id.insert(k.name.clone(), v.clone());
    }
    *t = with_id;
    let text = index::write_toml(old.as_deref(), top)
        .map_err(|e| CapError::InvalidArgs(format!("{path}:{e}")))?;
    d.finish_save(
        app,
        &path,
        tree,
        before.as_deref(),
        text.as_bytes(),
        no_replace,
    )?;
    Ok((path, id))
}

/// The field value as written before and after a patch.
#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub(crate) struct FieldSource {
    pub before: Option<String>,
    pub after: Option<String>,
    pub had_component: bool,
    pub had_entry: bool,
}

/// The selected fields and the source values they should restore, in the same order.
pub(crate) struct FieldsToSave<'a> {
    pub fields: Vec<(Entity, &'a str, &'a str)>,
    pub restore: Vec<Option<FieldSource>>,
}

type FieldSaveResult = Result<(String, u64, Vec<FieldSource>), CapError>;

/// Writes selected fields into an existing document, under the tree's usual revision check.
pub(crate) fn save_fields(
    app: &mut App,
    db: &Shared,
    path: &str,
    tree: Entity,
    expected_hash: Option<u128>,
    request: FieldsToSave<'_>,
) -> FieldSaveResult {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let edits = crate::text::write_scene_fields(&app.registry, tree, &request.fields)
            .map_err(CapError::InvalidArgs)?;
        save_field_document(app, db, path, tree, expected_hash, edits, request.restore)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (
            app,
            db,
            path,
            tree,
            expected_hash,
            request.fields,
            request.restore,
        );
        Err(CapError::Failed("no project files in the browser".into()))
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn save_field_document(
    app: &mut App,
    db: &Shared,
    path: &str,
    tree: Entity,
    expected_hash: Option<u128>,
    edits: Vec<crate::text::FieldEdit>,
    restore: Vec<Option<FieldSource>>,
) -> FieldSaveResult {
    let path = normalize(path)?;
    let kind = entity_kind(&path)?;
    let before = lock(db)
        .read_for_save(&app.registry, &path, Some(tree), expected_hash)?
        .ok_or_else(|| CapError::NotFound(path.clone()))?;
    let text = String::from_utf8_lossy(&before);
    let invalid = |why| CapError::InvalidArgs(format!("{path}: {why}"));
    let file = parse_toml(&text).map_err(|errors| invalid(errors[0].to_string()))?;
    index::check_kind(&kind, &file).map_err(|e| invalid(e.to_string()))?;
    let id = id_of_file(&file).ok_or_else(|| invalid("the file has no asset id".into()))?;
    if app
        .registry
        .get::<AssetId>(tree)
        .is_some_and(|asset| asset.id != id)
    {
        return Err(invalid("the tree originated from another asset".into()));
    }
    let original = file.as_table().expect("checked to be an entity file");
    let mut top = original.clone();
    let mut document = luna_data::Edit::open(&text, luna_data::toml::Width::F32)
        .map_err(|errors| invalid(errors[0].to_string()))?;
    let mut sources = Vec::with_capacity(edits.len());
    for (edit, restore) in edits.iter().zip(&restore) {
        let (old_path, had_component, had_entry) = field_path(original, &kind, edit);
        let old_path: Vec<&str> = old_path.iter().map(String::as_str).collect();
        let before = document.value_source(&old_path);
        if let Some(source) = restore
            && before != source.after
        {
            return Err(CapError::Conflict(format!(
                "{path}: {}.{} changed on disk",
                edit.entity_name, edit.field
            )));
        }
        let remove = restore
            .as_ref()
            .is_some_and(|source| source.before.is_none());
        let write = !remove && (restore.is_some() || !edit.implicit || before.is_some());
        if write || before.is_some() {
            patch_field(&mut top, &kind, edit, restore.as_ref(), write).map_err(invalid)?;
        }
        sources.push(FieldSource {
            before,
            after: None,
            had_component,
            had_entry,
        });
    }
    document.apply(&top);
    for ((source, edit), restore) in sources.iter_mut().zip(&edits).zip(&restore) {
        let (field, _, _) = field_path(&top, &kind, edit);
        let field: Vec<&str> = field.iter().map(String::as_str).collect();
        if let Some(atom) = restore.as_ref().and_then(|source| source.before.as_deref()) {
            document
                .restore_value_source(&field, atom)
                .map_err(invalid)?;
        }
        source.after = document.value_source(&field);
    }
    let updated = document.text();
    if restore.iter().any(Option::is_some) {
        let model = parse_toml(&updated).map_err(|errors| invalid(errors[0].to_string()))?;
        read_doc(&mut app.registry, &model).map_err(|errors| invalid(errors[0].to_string()))?;
    }
    lock(db).finish_save(
        app,
        &path,
        Some(tree),
        Some(&before),
        updated.as_bytes(),
        false,
    )?;
    Ok((path, id, sources))
}

#[cfg(not(target_arch = "wasm32"))]
fn field_path(top: &Table, kind: &str, edit: &crate::text::FieldEdit) -> (Vec<String>, bool, bool) {
    let mut path = Vec::new();
    let row = if edit.entity_name == "root" {
        path.push(kind.to_string());
        top.get(kind).and_then(Item::as_table)
    } else {
        path.push("entity".into());
        let (i, row) = match top.get("entity").map(|item| &item.value) {
            Some(Value::Array(rows)) => entry_index(rows, &edit.entity_name)
                .map_or((rows.len(), None), |i| (i, rows[i].as_table())),
            _ => (0, None),
        };
        path.push(i.to_string());
        row
    };
    let key = row
        .and_then(|row| row.get(&edit.component_name))
        .map_or(&edit.component_key, |_| &edit.component_name);
    path.extend([key.clone(), edit.field.clone()]);
    (
        path,
        row.is_some_and(|row| row.get(key).is_some()),
        row.is_some(),
    )
}

#[cfg(not(target_arch = "wasm32"))]
fn entry_index(rows: &[Item], name: &str) -> Option<usize> {
    rows.iter().position(|row| {
        row.as_table()
            .and_then(|row| row.get("name"))
            .and_then(Item::as_str)
            == Some(name)
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn patch_field(
    top: &mut Table,
    kind: &str,
    edit: &crate::text::FieldEdit,
    restore: Option<&FieldSource>,
    write: bool,
) -> Result<(), String> {
    let (path, _, _) = field_path(top, kind, edit);
    let key = &path[path.len() - 2];
    let mut entry_index = None;
    let row = if edit.entity_name == "root" {
        top.get_mut(kind).unwrap()
    } else {
        if top.get("entity").is_none() {
            top.insert("entity", Item::new(Value::Array(Vec::new())));
        }
        let Value::Array(rows) = &mut top.get_mut("entity").unwrap().value else {
            return Err("entity must be an array of tables".into());
        };
        let i: usize = path[1].parse().unwrap();
        if i == rows.len() {
            if !edit.entity_name.contains('/') {
                return Err(format!("no source entry for {}", edit.entity_name));
            }
            let mut row = Table::new();
            row.insert("name", Item::new(Value::String(edit.entity_name.clone())));
            rows.push(Item::new(Value::Table(row)));
        }
        entry_index = Some(i);
        &mut rows[i]
    };
    let Value::Table(row) = &mut row.value else {
        return Err(format!("{} is not a table", edit.entity_name));
    };
    if row.get(key).is_none() {
        row.insert(key, Item::new(Value::Table(Table::new())));
    }
    let Value::Table(fields) = &mut row.get_mut(key).unwrap().value else {
        return Err(format!(
            "{}.{key} is not a component table",
            edit.entity_name
        ));
    };
    if write {
        // An undo with a written source restores its exact value after the model edit.
        fields.insert(edit.field.clone(), edit.value.clone());
    } else {
        fields.remove(&edit.field);
        if fields.is_empty() && restore.is_some_and(|source| !source.had_component) {
            row.remove(key);
        }
        if row.len() == 1
            && restore.is_some_and(|source| !source.had_entry)
            && let Some(i) = entry_index
            && let Value::Array(rows) = &mut top.get_mut("entity").unwrap().value
        {
            rows.remove(i);
            if rows.is_empty() {
                top.remove("entity");
            }
        }
    }
    Ok(())
}

/// The kind of entity file `path` from its name, `<name>.<kind>`; INVALID for another
/// name.
pub(crate) fn entity_kind(path: &str) -> Result<String, CapError> {
    match index::kind_of_name(path) {
        Some(kind) if !index::SCHEMA_KINDS.contains(&kind) => Ok(kind.to_string()),
        _ => Err(CapError::InvalidArgs(format!(
            "`{path}` is no entity file's name: a scene is `<name>.scene`, a data asset `<name>.<kind>`"
        ))),
    }
}

/// Gives the characters a language (`fr`) is drawn with that no string table holds.
pub type DrawnCharacters = fn(&str) -> String;

/// Reads the model of a project for feature tags as a game does when it starts, and gives why
/// it would not open.
pub type ProjectCheck = fn(&Item, &[String]) -> Result<(), String>;

/// Has every cook keep, in the fonts it cuts, the characters `of` returns for each language it
/// packs: what `owner` draws in that language that no string table holds, as `luna.i18n` does
/// the digits and separators of its numbers. Naming an owner again replaces its function.
/// Nothing while `luna.assets` is not loaded.
pub fn keep_characters(registry: &Registry, owner: &str, of: DrawnCharacters) {
    if let Some(db) = get(registry) {
        let characters = &mut lock(&db).characters;
        characters.retain(|(o, _)| o != owner);
        characters.push((owner.to_string(), of));
    }
}

/// Has every cook ask `check` about the project it packs, with the feature tags it cooked
/// for, and fail on its error: what reads the project when the packed game starts, so a pack
/// that would not open is never written. Nothing while `luna.assets` is not loaded.
pub fn check_packed_project(registry: &Registry, check: ProjectCheck) {
    if let Some(db) = get(registry) {
        lock(&db).project_check = Some(check);
    }
}

/// Where a project file's bytes are, as [`project_file_source`] finds them: two sources are
/// equal while they are the same bytes, so a reader can keep what it made of them.
#[derive(Clone)]
pub struct FileSource(Source);

#[derive(Clone)]
enum Source {
    /// A mounted pack's entry: the pack, and where in it the entry's bytes start.
    Packed(std::sync::Weak<dyn AsRef<[u8]> + Send + Sync>, usize),
    /// A file of the root: its path, when it was written and its length.
    Disk(std::path::PathBuf, Option<std::time::SystemTime>, u64),
}

impl PartialEq for FileSource {
    fn eq(&self, other: &FileSource) -> bool {
        match (&self.0, &other.0) {
            (Source::Packed(a, at), Source::Packed(b, bt)) => a.ptr_eq(b) && at == bt,
            (Source::Disk(a, am, al), Source::Disk(b, bm, bl)) => a == b && am == bm && al == bl,
            _ => false,
        }
    }
}

/// Where the project file `path` is, as [`project_files`] would read it (the newest mount that
/// holds it, then natively the root), without reading it; `None` when there is none.
pub fn project_file_source(registry: &Registry, path: &str) -> Option<FileSource> {
    let db = get(registry)?;
    let (root, mounts) = {
        let d = lock(&db);
        (d.root.clone(), d.mounts.clone())
    };
    for pack in mounts.iter().rev() {
        if let Some(e) = pack.get_path(path) {
            let at = e.data.as_ptr() as usize;
            return Some(FileSource(Source::Packed(pack.identity(), at)));
        }
    }
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    let file = Path::new(&root).join(path);
    let meta = std::fs::metadata(&file).ok().filter(|m| m.is_file())?;
    Some(FileSource(Source::Disk(
        file,
        meta.modified().ok(),
        meta.len(),
    )))
}

/// The files below directory `prefix` of the project (`strings/`), by path relative to the
/// root, each path once: the mounted packs' entries, newest mount first, then natively the files
/// below that directory of the root. Empty while `luna.assets` is not loaded.
pub fn project_files(registry: &Registry, prefix: &str) -> Vec<(String, Vec<u8>)> {
    let Some(db) = get(registry) else {
        return Vec::new();
    };
    let (root, mounts) = {
        let d = lock(&db);
        (d.root.clone(), d.mounts.clone())
    };
    let mut out: Vec<(String, Vec<u8>)> = Vec::new();
    let seen = |out: &[(String, Vec<u8>)], path: &str| out.iter().any(|(p, _)| p == path);
    for pack in mounts.iter().rev() {
        for e in pack.list(prefix) {
            if !seen(&out, e.path) {
                out.push((e.path.to_string(), e.data.to_vec()));
            }
        }
    }
    if cfg!(target_arch = "wasm32") {
        return out;
    }
    let mut dirs = vec![prefix.trim_end_matches('/').to_string()];
    let mut files = Vec::new();
    while let Some(dir) = dirs.pop() {
        let Ok(read) = std::fs::read_dir(Path::new(&root).join(&dir)) else {
            continue;
        };
        for item in read.flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            let path = match dir.is_empty() {
                true => name,
                false => format!("{dir}/{name}"),
            };
            match item.file_type() {
                Ok(t) if t.is_dir() => dirs.push(path),
                Ok(_) => files.push(path),
                Err(_) => {}
            }
        }
    }
    files.sort();
    for path in files {
        if !seen(&out, &path)
            && let Ok(data) = std::fs::read(Path::new(&root).join(&path))
        {
            out.push((path, data));
        }
    }
    out
}
