//! Watching: every `ScriptSettings.watch_ms` milliseconds the system `luna.script.watch` looks
//! at the size and modification time of each loaded trusted script module's files. A module
//! whose files changed, and are the same at the next look (a file being written changes from
//! look to look), is reloaded at the frame's invoke boundary, through `module.reload`, if its
//! new source reads; if it does not, the module keeps running and `script.list` shows why
//! until the next save.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use luna_app::ModuleCache;
use luna_ecs::Registry;
use serde_json::json;

use crate::source::{Program, Source};

/// The system's name.
pub(crate) const WATCH: &str = "luna.script.watch";

/// The watch of each App's script host, found from the App's Registry.
static WATCHES: ModuleCache<Mutex<Watch>> = ModuleCache::new();

/// What the watch of one App knows.
#[derive(Default)]
pub(crate) struct Watch {
    /// When it looks at the files next.
    next: Option<Instant>,
    modules: HashMap<String, Watched>,
    /// The changed files of each module with a reload queued at this frame's end.
    reloading: HashMap<String, Vec<PathBuf>>,
}

/// A file's size and modification time; none while it cannot be read.
type Stamp = Option<(u64, SystemTime)>;

fn stamp(path: &Path) -> Stamp {
    let m = std::fs::metadata(path).ok()?;
    Some((m.len(), m.modified().ok()?))
}

/// A loaded module the watch looks at.
pub(crate) struct Watched {
    pub(crate) dir: PathBuf,
    pub(crate) entry: String,
    /// How its program is built: see [`Program::build`].
    pub(crate) platform: bool,
    pub(crate) compiled: bool,
    /// The modules whose contract modules its files may import.
    pub(crate) imports: Vec<String>,
    /// Its files, by path below `dir`, as the load that runs saw them.
    files: Vec<(String, Stamp)>,
    /// The files as the last look saw them, when they were not as loaded.
    settling: Option<Vec<Stamp>>,
}

impl Watched {
    /// Whether the source on disk reads: its files transform and import what they may.
    fn check(&self, name: &str) -> Result<(), String> {
        let source = Source::Dir(self.dir.clone());
        let (platform, compiled) = (self.platform, self.compiled);
        let built =
            Program::build(
                &source,
                &self.entry,
                platform,
                compiled,
                None,
                |import| match self.imports.iter().any(|m| m == import) {
                    true => Ok(String::new()),
                    false => Err(crate::module::not_required(name, import)),
                },
            );
        built.map(drop)
    }
}

/// Makes `watch` the watch of `registry`'s App.
pub(crate) fn serve(registry: &Registry, watch: &std::sync::Arc<Mutex<Watch>>) {
    WATCHES.set(registry, watch);
}

/// Module `name` loaded from `module`'s directory with the files `files`: the watch looks at
/// them from now on. A file it saw change keeps the stamp it saw, so a save made while the
/// module loaded is seen next time.
pub(crate) fn loaded(registry: &mut Registry, name: &str, mut module: Watched, files: &[String]) {
    let Some(watch) = WATCHES.get(registry) else {
        return;
    };
    let mut watch = watch.lock().unwrap();
    if let Some(changed) = watch.reloading.remove(name) {
        for file in changed {
            luna_app::report_file_change(registry, &file.to_string_lossy(), "disk", Some(name));
        }
    }
    let seen = watch.modules.remove(name).map_or(Vec::new(), |m| m.files);
    let stamped = |file: &String| {
        let known = seen.iter().find(|(f, _)| f == file);
        let at = known.map_or_else(|| stamp(&module.dir.join(file)), |(_, s)| *s);
        (file.clone(), at)
    };
    module.files = files.iter().map(stamped).collect();
    watch.modules.insert(name.to_string(), module);
}

/// Module `name` unloads: unless it does for a reload the watch queued, the watch forgets it.
pub(crate) fn unloading(registry: &Registry, name: &str) {
    let Some(watch) = WATCHES.get(registry) else {
        return;
    };
    let mut watch = watch.lock().unwrap();
    if !watch.reloading.contains_key(name) {
        watch.modules.remove(name);
    }
}

impl Watched {
    pub(crate) fn new(dir: PathBuf, entry: String, platform: bool, compiled: bool) -> Watched {
        Watched {
            dir,
            entry,
            platform,
            compiled,
            imports: Vec::new(),
            files: Vec::new(),
            settling: None,
        }
    }
}

/// The system: see the module's doc.
pub(crate) fn poll(registry: &mut Registry, watch: &Mutex<Watch>) {
    let ms = crate::settings(registry).watch_ms;
    let mut watch = watch.lock().unwrap();
    // The reloads the last look queued ran at that frame's end, whatever they ended with.
    watch.reloading.clear();
    let now = Instant::now();
    if ms == 0 || watch.next.is_some_and(|t| now < t) {
        return;
    }
    watch.next = Some(now + Duration::from_millis(ms.into()));
    let mut changed = Vec::new();
    for (name, m) in &mut watch.modules {
        let now: Vec<Stamp> = (m.files.iter())
            .map(|(file, _)| stamp(&m.dir.join(file)))
            .collect();
        if now.iter().eq(m.files.iter().map(|(_, loaded)| loaded)) {
            m.settling = None;
            continue;
        }
        // A file being written is another at each look: a save is whole once two looks in
        // a row see the same.
        if m.settling.as_ref() != Some(&now) {
            m.settling = Some(now);
            continue;
        }
        m.settling = None;
        let mut files = Vec::new();
        for ((file, loaded), observed) in m.files.iter_mut().zip(now) {
            if std::mem::replace(loaded, observed) != observed {
                files.push(m.dir.join(file));
            }
        }
        changed.push((name.clone(), files));
    }
    for (name, files) in changed {
        let queued = watch.modules[&name].check(&name).and_then(|()| {
            let args = json!({ "name": name });
            let queued = luna_app::invoke_async(registry, "module.reload", args);
            queued.map_err(|e| format!("its reload could not be queued: {e:?}"))
        });
        match queued {
            Ok(_) => {
                watch.reloading.insert(name, files);
            }
            Err(why) => {
                crate::record_error(registry, &name, format!("script module `{name}`: {why}"))
            }
        }
    }
}
