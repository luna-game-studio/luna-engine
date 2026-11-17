//! The module `luna.i18n`: its data, its cache of tables and its systems.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use luna_app::lang::{self, LangError};
use luna_app::{
    Module, ModuleContext, ModuleError, ModuleExports, ModuleManifest, Slot, SlotOwner,
    StringsFile, state_blob,
};
use luna_ecs::{
    ChannelDesc, ChannelId, Component, QueryState, Registry, Stage, Symbol, SystemDesc, component,
};

use icu_properties::props::{BidiClass, Script};
use icu_properties::{CodePointMapData, PropertyNamesShort, PropertyParser};

use crate::format::{self, Format};
use crate::message::Part;
use crate::pseudo;
use crate::table::{self, File, Msg};
use crate::{Arg, Args, Text};

/// Name of the module and of its singleton.
pub const I18N: &str = "luna.i18n";
/// Blob on the singleton: the languages the game lists, one tag per line, English first.
pub const LANGUAGES_BLOB: &str = "luna-i18n::languages";
/// Blob on the singleton: 16-byte records of a font entity (`u64`), a language symbol (`u32`,
/// 0 for a script) and a script tag (`[u8; 4]`, zero for a language).
pub const FONTS_BLOB: &str = "luna-i18n::fonts";
/// Blob on the singleton: a language asked for with deferred commands ([`request_language`]),
/// the tag as text; the next `luna.i18n.switch` writes it to `I18nSettings` and removes it.
pub const REQUEST_BLOB: &str = "luna-i18n::request";
/// Label of the system that applies a change of language, in `First`.
pub const SWITCH: &str = "luna.i18n.switch";
/// Label of the system that reads saved tables again, in `Last`, natively.
pub const WATCH: &str = "luna.i18n.watch";

/// Where the project's tables are, below its root and in its packs.
const PROJECT_DIR: &str = "strings/";
/// The owner of the project's tables.
pub(crate) const PROJECT: &str = "project";
/// The pseudo-locale, built from English.
const PSEUDO: &str = "en-XA";

component! {
    /// On the `luna.i18n` singleton: the language asked for, a BCP 47 tag; empty for the
    /// player's.
    #[derive(Default)]
    pub struct I18nSettings { #[symbol] pub language: u32 }
}

component! {
    /// On the `luna.i18n` singleton: the language shown, one the game lists or `en-XA`.
    #[derive(Default)]
    pub struct I18nState { #[symbol] pub language: u32 }
    flags: OUTPUT
}

component! {
    /// A change of the active language; `from` equals `to` when the active language's tables
    /// were read again.
    #[derive(Default)]
    pub struct LanguageChanged { #[symbol] pub from: u32, #[symbol] pub to: u32 }
}

/// A table's path, text, and whether it is JSON.
type Read = (String, Vec<u8>, bool);

/// The tables of one owner: a module, or the project.
pub(crate) struct Source {
    pub(crate) owner: String,
    /// What the tables were read from.
    read: Vec<Read>,
    /// The files a module's tables are, which the watch reads again; none when embedded.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    paths: Vec<PathBuf>,
    /// The directories those files are in, where the watch finds tables added or removed.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    dirs: Vec<PathBuf>,
    pub(crate) files: Vec<File>,
    /// What reading each table found wrong, by the table's path.
    pub(crate) problems: Vec<(String, String)>,
}

/// What `luna.i18n` keeps for its Registry: the tables, the language and what resolves in it.
pub(crate) struct Cache {
    pub(crate) sources: Vec<Source>,
    /// Language → id → message; the project's ids over the modules'.
    merged: HashMap<String, HashMap<String, Arc<Msg>>>,
    /// The languages listed: the blob's, else English and every table's.
    pub(crate) listed: Vec<String>,
    /// The blob the list was read from.
    pub(crate) listed_from: Option<Vec<u8>>,
    /// The `I18nSettings` language last applied.
    requested: Option<u32>,
    /// The language `I18nState` shows, for readers that do not read the component (a system's
    /// chunk, which declares what it reads).
    shown: String,
    /// The active language, then its listed fallbacks, then English.
    chain: Vec<String>,
    /// Each id the active language shows, with the index in `chain` it was found at.
    view: HashMap<String, (usize, Arc<Msg>)>,
    /// Each language of `chain`'s numbers and plural rules.
    formats: Vec<Format>,
    /// The tables changed since the last switch.
    dirty: bool,
    /// A table of the active chain was read again since the last switch.
    reloaded: bool,
    /// The project index's revision the remaps were resolved against.
    revision: u64,
    /// When the watch looks at the table files next.
    #[cfg(not(target_arch = "wasm32"))]
    next_watch: Option<std::time::Instant>,
    /// What was logged, so each problem is logged once.
    logged: Mutex<HashSet<String>>,
    changed: ChannelId,
}

pub(crate) static CACHE: Slot<Cache> = Slot::new();

impl Cache {
    fn active(&self) -> &str {
        self.chain.first().map_or("en", String::as_str)
    }

    /// Replaces the tables of `owner` with those `read`; `paths` are the files to watch and
    /// `dirs` the directories to find tables added in. A table of the active chain that arrives,
    /// changes or goes makes the next switch send `LanguageChanged` from and to the active
    /// language.
    fn set_tables(
        &mut self,
        owner: &str,
        read: Vec<Read>,
        paths: Vec<PathBuf>,
        dirs: Vec<PathBuf>,
    ) {
        let was = self.sources.iter().find(|s| s.owner == owner);
        let was = was.map_or(&[][..], |s| &s.read[..]);
        let in_chain = |a: &[Read], b: &[Read]| {
            let languages = a.iter().filter(|r| !b.contains(r));
            let mut languages = languages.filter_map(|r| table::language_of(&r.0));
            languages.any(|l| self.chain.iter().any(|c| c == l))
        };
        let reloaded = in_chain(&read, was) || in_chain(was, &read);
        self.reloaded |= reloaded;
        let prefix = match owner {
            PROJECT => String::new(),
            name => table::prefix(name),
        };
        let mut tables = Vec::new();
        let mut problems = Vec::new();
        for (path, bytes, json) in &read {
            let who = table::Owner {
                name: owner,
                prefix: &prefix,
            };
            let (file, found) = table::read(path, bytes, *json, who);
            for p in found {
                log::error!("luna.i18n: {p}");
                problems.push((path.clone(), p));
            }
            tables.extend(file);
        }
        self.sources.retain(|s| s.owner != owner);
        let source = Source {
            owner: owner.to_string(),
            read,
            paths,
            dirs,
            files: tables,
            problems,
        };
        match owner == PROJECT {
            true => self.sources.insert(0, source),
            false => self.sources.push(source),
        }
        self.dirty = true;
    }

    fn merge(&mut self) {
        let mut merged: HashMap<String, HashMap<String, Arc<Msg>>> = HashMap::new();
        for file in self.sources.iter().flat_map(|s| &s.files) {
            let ids = merged.entry(file.language.clone()).or_default();
            for m in &file.messages {
                ids.entry(m.id.clone())
                    .or_insert_with(|| Arc::new(m.clone()));
            }
        }
        self.merged = merged;
        self.dirty = false;
    }

    /// The languages of the tables, English first.
    fn table_languages(&self) -> Vec<String> {
        let tables = self
            .merged
            .keys()
            .filter(|l| !["en", PSEUDO].contains(&l.as_str()));
        let mut out: Vec<String> = tables.cloned().collect();
        out.sort();
        out.insert(0, "en".to_string());
        out
    }

    /// Makes `language` active: the chain, and what each id shows.
    fn show(&mut self, language: &str) {
        let mut chain = match language {
            PSEUDO => {
                let english = self.merged.get("en").into_iter().flatten();
                let pseudo = english.map(|(id, m)| (id.clone(), Arc::new(pseudo::message(m))));
                let pseudo = pseudo.collect();
                self.merged.insert(PSEUDO.to_string(), pseudo);
                vec![PSEUDO.to_string()]
            }
            _ => lang::chain(language, &self.listed).unwrap_or_default(),
        };
        if !chain.iter().any(|l| l == "en") {
            chain.push("en".to_string());
        }
        let mut view = HashMap::new();
        for (i, l) in chain.iter().enumerate() {
            for (id, m) in self.merged.get(l).into_iter().flatten() {
                view.entry(id.clone()).or_insert_with(|| (i, m.clone()));
            }
        }
        self.formats = chain.iter().map(|l| Format::new(l)).collect();
        self.chain = chain;
        self.view = view;
    }

    fn log_once(&self, what: String, message: impl FnOnce() -> String) {
        let mut logged = self.logged.lock().unwrap_or_else(|e| e.into_inner());
        if logged.insert(what) {
            log::warn!("luna.i18n: {}", message());
        }
    }

    fn text(&self, key: &str, args: &Args) -> String {
        let Some((i, m)) = self.view.get(key) else {
            self.log_once(format!("key\0{key}"), || {
                let english = self.merged.get("en").into_iter().flat_map(|ids| ids.keys());
                match nearest(key, english) {
                    Some(n) => format!("no message \"{key}\"; nearest: {n}"),
                    None => format!("no message \"{key}\""),
                }
            });
            return key.to_string();
        };
        self.format(*i, key, m, args)
    }

    /// Message `m` with `args`, found at `chain[i]`, in that language.
    fn format(&self, i: usize, key: &str, m: &Msg, args: &Args) -> String {
        let f = &self.formats[i];
        let form = || {
            let count = args.get("count")?;
            let Some(n) = format::decimal(count) else {
                self.log_once(format!("count\0{key}"), || {
                    format!("{key}: count {count} is no number; showing the form other")
                });
                return None;
            };
            m.plural[f.category(&n)].as_ref()
        };
        let Some(template) = m.text.as_ref().or_else(form).or(m.plural[5].as_ref()) else {
            return String::new();
        };
        let mut out = String::new();
        for part in &template.parts {
            let name = match part {
                Part::Lit(s) => {
                    out.push_str(s);
                    continue;
                }
                Part::Arg(name) => name,
            };
            match args.get(name) {
                Some(a @ (Arg::Int(_) | Arg::Number(_))) => out.push_str(&f.number(a)),
                Some(Arg::Str(s)) => isolate(&mut out, s, f.rtl),
                Some(Arg::Message(k)) => {
                    let inner = (i..self.chain.len()).find_map(|j| {
                        let m = self.merged.get(&self.chain[j])?.get(k)?;
                        Some(self.format(j, k, m, &Args::default()))
                    });
                    let inner = inner.unwrap_or_else(|| self.text(k, &Args::default()));
                    isolate(&mut out, &inner, f.rtl);
                }
                None => {
                    self.log_once(format!("arg\0{key}\0{name}"), || {
                        format!("{key}: no argument {name}")
                    });
                    out.push('{');
                    out.push_str(name);
                    out.push('}');
                }
            }
        }
        out
    }
}

/// Appends `s` to `out`, between isolates when its direction differs from the message's: its
/// first strong character's. Text without one goes in bare.
fn isolate(out: &mut String, s: &str, rtl: bool) {
    let class = CodePointMapData::<BidiClass>::new();
    let strong = s.chars().find_map(|c| match class.get(c) {
        BidiClass::LeftToRight => Some(false),
        BidiClass::RightToLeft | BidiClass::ArabicLetter => Some(true),
        _ => None,
    });
    match strong {
        Some(r) if r != rtl => {
            out.push(if r { '\u{2067}' } else { '\u{2066}' });
            out.push_str(s);
            out.push('\u{2069}');
        }
        _ => out.push_str(s),
    }
}

/// The id of `ids` nearest to `id` by edits, the first in order among equals.
pub(crate) fn nearest<'a>(id: &str, ids: impl Iterator<Item = &'a String>) -> Option<&'a str> {
    let distance = |a: &str, b: &str| {
        let b: Vec<char> = b.chars().collect();
        let mut row: Vec<usize> = (0..=b.len()).collect();
        for (i, ca) in a.chars().enumerate() {
            let mut diagonal = row[0];
            row[0] = i + 1;
            for (j, &cb) in b.iter().enumerate() {
                let next = (row[j + 1] + 1)
                    .min(row[j] + 1)
                    .min(diagonal + (ca != cb) as usize);
                diagonal = row[j + 1];
                row[j + 1] = next;
            }
        }
        row[b.len()]
    };
    ids.map(|i| (distance(id, i), i.as_str()))
        .min()
        .map(|(_, i)| i)
}

/// What the requested language resolves to among the listed ones; an error leaves it as it is.
fn target(registry: &Registry, c: &Cache) -> Result<String, LangError> {
    let symbol = settings(registry).language;
    target_of(registry.symbol_name(Symbol(symbol)).unwrap_or(""), c)
}

/// What a request for `requested` (empty for the player's) resolves to among the listed ones.
fn target_of(requested: &str, c: &Cache) -> Result<String, LangError> {
    if requested.is_empty() {
        return Ok(crate::testing::system_languages()
            .iter()
            .find_map(|tag| lang::chain(tag, &c.listed).ok()?.into_iter().next())
            .unwrap_or_else(|| "en".to_string()));
    }
    match lang::parse(requested)? {
        tag if tag == PSEUDO => Ok(tag),
        tag => lang::resolve(&tag, &c.listed),
    }
}

fn settings(registry: &Registry) -> I18nSettings {
    let e = registry.find_singleton(I18N);
    e.and_then(|e| registry.get::<I18nSettings>(e).copied())
        .unwrap_or_default()
}

/// The tags of a languages blob, one per line.
fn listed(blob: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(blob);
    let tags = text.lines().map(str::trim).filter(|l| !l.is_empty());
    tags.map(str::to_string).collect()
}

/// Brings the active language up to date with the settings, the list and the tables, and sends
/// `LanguageChanged` when it changed.
pub(crate) fn apply(registry: &mut Registry, c: &mut Cache) {
    if c.dirty {
        c.merge();
    }
    let blob = state_blob(registry, I18N, LANGUAGES_BLOB).map(<[u8]>::to_vec);
    c.listed = match &blob {
        Some(b) if !b.is_empty() => listed(b),
        _ => c.table_languages(),
    };
    c.listed_from = blob;
    c.requested = Some(settings(registry).language);
    c.revision = luna_scene::index_revision(registry);
    let from = c.active().to_string();
    let to = match target(registry, c) {
        Ok(to) => to,
        Err(e) => {
            log::error!("luna.i18n: I18nSettings.language: {e}");
            from.clone()
        }
    };
    let first = c.chain.is_empty();
    c.show(&to);
    let files = c.sources.iter().flat_map(|s| &s.files);
    crate::remap::write(registry, files, &c.chain);
    c.shown = to.clone();
    let e = registry.singleton(I18N);
    let to_symbol = registry.intern(&to).0;
    registry.insert(
        e,
        (I18nState {
            language: to_symbol,
        },),
    );
    let reloaded = std::mem::take(&mut c.reloaded);
    if !first && (from != to || reloaded) {
        let from_symbol = registry.intern(&from).0;
        let record = [from_symbol.to_le_bytes(), to_symbol.to_le_bytes()].concat();
        registry
            .send_event(c.changed, &record, &[])
            .expect("LanguageChanged records fit their channel");
    }
}

/// The tables `exports` names, read, and the files among them.
fn module_tables(exports: &ModuleExports) -> (Vec<Read>, Vec<PathBuf>) {
    let mut read = Vec::new();
    let mut paths = Vec::new();
    for f in &exports.strings {
        match f {
            StringsFile::Embedded(path, json) => {
                read.push((path.to_string(), json.as_bytes().to_vec(), true))
            }
            StringsFile::File(path) => paths.push(path.clone()),
        }
    }
    read.extend(read_files(&paths));
    (read, paths)
}

/// The directories `paths` are in, each once.
fn dirs_of(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = paths
        .iter()
        .filter_map(|p| p.parent())
        .map(Into::into)
        .collect();
    dirs.sort();
    dirs.dedup();
    dirs
}

/// The tables in `dirs`: `*.strings.toml` and `*.strings.json`, sorted.
#[cfg(not(target_arch = "wasm32"))]
fn tables_in(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let listed = dirs
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flatten();
    let mut paths: Vec<PathBuf> = listed
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| {
            let p = p.to_string_lossy();
            p.ends_with(".strings.toml") || p.ends_with(".strings.json")
        })
        .collect();
    paths.sort();
    paths
}

/// The table files at `paths` that read.
fn read_files(paths: &[PathBuf]) -> Vec<Read> {
    let read = |path: &PathBuf| {
        let bytes = std::fs::read(path).ok()?;
        let path = path.to_string_lossy().into_owned();
        let json = path.ends_with(".json");
        Some((path, bytes, json))
    };
    paths.iter().filter_map(read).collect()
}

/// The system `luna.i18n.watch`: every `AssetSettings.watch_ms` milliseconds (0 turns it off),
/// reads the project's tables and modules' table files again, with the tables added to or
/// removed from the directories those files are in; a changed one replaces its owner's tables.
// shortcut: compares the files' bytes rather than their size and time; stat them when tables
// grow large enough for reading them every interval to show.
#[cfg(not(target_arch = "wasm32"))]
fn watch(registry: &Registry, c: &mut Cache) {
    let assets = registry.find_singleton(luna_scene::ASSETS);
    let settings = assets.and_then(|e| registry.get::<luna_scene::AssetSettings>(e));
    let ms = settings.copied().unwrap_or_default().watch_ms;
    let now = std::time::Instant::now();
    if ms == 0 || c.next_watch.is_some_and(|t| now < t) {
        return;
    }
    c.next_watch = Some(now + std::time::Duration::from_millis(ms.into()));
    let mut changed = Vec::new();
    for s in &c.sources {
        let (read, paths) = match s.owner == PROJECT {
            true => (project_tables(registry), Vec::new()),
            false if s.dirs.is_empty() => continue,
            false => {
                let paths = tables_in(&s.dirs);
                let embedded = s
                    .read
                    .iter()
                    .filter(|r| !s.paths.iter().any(|p| *p.to_string_lossy() == r.0));
                let read = embedded.cloned().chain(read_files(&paths)).collect();
                (read, paths)
            }
        };
        if read != s.read {
            changed.push((s.owner.clone(), read, paths, s.dirs.clone()));
        }
    }
    for (owner, read, paths, dirs) in changed {
        c.set_tables(&owner, read, paths, dirs);
    }
}

/// The project's tables, below its root and in its packs.
fn project_tables(registry: &Registry) -> Vec<Read> {
    let files = luna_scene::project_files(registry, PROJECT_DIR).into_iter();
    // `strings/<module>/` holds script and hot modules' tables in a pack.
    let own = files.filter(|(p, _)| !p[PROJECT_DIR.len()..].contains('/'));
    own.map(|(p, b)| {
        let json = p.ends_with(".json");
        (p, b, json)
    })
    .collect()
}

/// A script module's tables in the packs, under `strings/<module>/`, where the cook puts what
/// is in `strings/` beside its manifest.
fn script_tables(registry: &Registry, module: &str) -> Vec<Read> {
    let dir = format!("{PROJECT_DIR}{module}/");
    let files = luna_scene::project_files(registry, &dir).into_iter();
    let own = files.filter(|(p, _)| !p[dir.len()..].contains('/'));
    own.map(|(p, b)| {
        let json = p.ends_with(".json");
        (p, b, json)
    })
    .collect()
}

/// The `luna.i18n` module.
#[derive(Default)]
pub struct I18nModule {
    cache: Option<SlotOwner<Cache>>,
    /// Holds what the fonts blob names in use, so the residency sweep never unloads it.
    fonts: Option<Arc<luna_scene::DeclaredBlobs>>,
}

#[cfg(feature = "module")]
impl Module for I18nModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(I18N, env!("CARGO_PKG_VERSION"))
            .docs_dir("crates/luna-i18n/docs")
            .provides_label(SWITCH)
            .provides_label(WATCH)
            .contract_components(&["I18nSettings", "I18nState"])
            .contract_channels(&["LanguageChanged"])
            .contract_blobs(&[LANGUAGES_BLOB, FONTS_BLOB, REQUEST_BLOB])
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        luna_app::doc_files!("crates/luna-i18n/docs")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        crate::caps::register(ctx)?;
        let w = ctx.registry();
        w.register::<I18nSettings>();
        w.register::<I18nState>();
        w.register_blob(LANGUAGES_BLOB);
        w.register_blob(FONTS_BLOB);
        w.register_blob(REQUEST_BLOB);
        self.fonts = Some(luna_scene::entity_blob(w, FONTS_BLOB, 16, 0));
        let changed = w.register_channel(ChannelDesc {
            record: LanguageChanged::descriptor(),
            capacity: 64,
            payload_bytes: 0,
        })?;
        let e = w.singleton(I18N);
        if w.get::<I18nSettings>(e).is_none() {
            w.insert(e, (I18nSettings::default(),));
        }
        let cache = Cache {
            sources: Vec::new(),
            merged: HashMap::new(),
            listed: Vec::new(),
            listed_from: None,
            requested: None,
            shown: String::new(),
            chain: Vec::new(),
            view: HashMap::new(),
            formats: Vec::new(),
            dirty: true,
            reloaded: false,
            revision: 0,
            #[cfg(not(target_arch = "wasm32"))]
            next_watch: None,
            logged: Mutex::default(),
            changed,
        };
        let owner = CACHE.own(w, Some(cache));
        apply(w, owner.write().as_mut().expect("the cache is full"));
        self.cache = Some(owner.clone());

        let hooked = owner.clone();
        ctx.on_module_enabled(move |registry, exports| {
            let mut c = hooked.write();
            let c = c.as_mut().expect("the cache is full");
            let name = &exports.manifest.name;
            let (mut tables, paths) = module_tables(exports);
            if exports.manifest.build == luna_app::Build::Script
                && tables.is_empty()
                && paths.is_empty()
            {
                tables = script_tables(registry, name);
            }
            if name == luna_scene::ASSETS {
                luna_scene::keep_characters(registry, I18N, crate::drawn_characters);
                c.set_tables(PROJECT, project_tables(registry), Vec::new(), Vec::new());
            } else if !tables.is_empty() || !paths.is_empty() {
                let dirs = dirs_of(&paths);
                c.set_tables(name, tables, paths, dirs);
            } else if c.sources.iter().any(|s| s.owner == *name) {
                // Enabled again without tables: the old ones go.
                c.set_tables(name, Vec::new(), Vec::new(), Vec::new());
            } else {
                return;
            }
            apply(registry, c);
        });

        let switch = SystemDesc {
            labels: vec![SWITCH.into()],
            exclusive: true,
            ..SystemDesc::new(SWITCH, Stage::First)
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            let watching = owner.clone();
            let desc = SystemDesc {
                labels: vec![WATCH.into()],
                exclusive: true,
                ..SystemDesc::new(WATCH, Stage::Last)
            };
            ctx.system(desc, move |registry, _: &mut QueryState<()>| {
                watch(
                    registry,
                    watching.write().as_mut().expect("the cache is full"),
                );
            })?;
        }
        let switching = owner;
        ctx.system(switch, move |registry, _: &mut QueryState<()>| {
            let mut c = switching.write();
            let c = c.as_mut().expect("the cache is full");
            take_request(registry);
            let blob = state_blob(registry, I18N, LANGUAGES_BLOB);
            if c.dirty
                || c.requested != Some(settings(registry).language)
                || blob != c.listed_from.as_deref()
                || c.revision != luna_scene::index_revision(registry)
            {
                apply(registry, c);
            }
        })?;
        Ok(())
    }

    fn unload(&mut self, registry: &mut Registry) {
        CACHE.clear(registry);
        self.cache = None;
        self.fonts = None;
    }
}

/// Calls `f` with each owner's tables, the project's first.
pub(crate) fn each_source(registry: &Registry, mut f: impl FnMut(&str, &[File])) {
    if let Some(c) = CACHE.read(registry) {
        c.sources.iter().for_each(|s| f(&s.owner, &s.files));
    }
}

/// The message `key` in the active language with `args`; the key itself when no language has it.
pub fn text(registry: &Registry, key: &str, args: Args) -> String {
    match CACHE.read(registry) {
        Some(c) => c.text(key, &args),
        None => key.to_string(),
    }
}

/// `text` as written, or its message resolved.
pub fn resolve(registry: &Registry, text: &Text) -> String {
    match text {
        Text::Plain(s) => s.clone(),
        Text::Message(m) => crate::text(registry, &m.key, m.args.clone()),
    }
}

/// The active language; English while `luna.i18n` is not loaded. Read from the module's own
/// state, not the `I18nState` component, so any code may read it.
pub fn language(registry: &Registry) -> String {
    if let Some(c) = CACHE.read(registry) {
        return match c.shown.as_str() {
            "" => "en".to_string(),
            shown => shown.to_string(),
        };
    }
    let e = registry.find_singleton(I18N);
    let state = e.and_then(|e| registry.get::<I18nState>(e));
    state
        .and_then(|s| registry.symbol_name(Symbol(s.language)))
        .filter(|l| !l.is_empty())
        .unwrap_or("en")
        .to_string()
}

/// The languages the game lists, English first.
pub fn languages(registry: &Registry) -> Vec<String> {
    CACHE
        .read(registry)
        .map_or_else(|| vec!["en".to_string()], |c| c.listed.clone())
}

/// Asks for language `tag` (empty for the player's), applied by the next `First`. Refuses a tag
/// that is not BCP 47, naming the tag to write.
pub fn set_language(registry: &mut Registry, tag: &str) -> Result<(), LangError> {
    let tag = match tag {
        "" => String::new(),
        t => lang::parse(t)?,
    };
    registry.register::<I18nSettings>();
    let e = registry.singleton(I18N);
    let language = registry.intern(&tag).0;
    registry.insert(e, (I18nSettings { language },));
    Ok(())
}

/// The language a request for `tag` (empty for the player's) reaches among the listed ones:
/// what `set_language` with it will show. Refuses a tag that is not BCP 47.
pub fn reached(registry: &Registry, tag: &str) -> Result<String, LangError> {
    match CACHE.read(registry) {
        Some(c) => target_of(tag, &c),
        None if tag.is_empty() => Ok("en".to_string()),
        None => lang::parse(tag),
    }
}

/// Asks for language `tag` (empty for the player's) with `cmds`, for code that holds the
/// Registry only to read: the request is written when the commands are applied and switched to
/// by the next `First`. Returns the language it reaches; refuses a tag that is not BCP 47, and
/// fails while `luna.i18n` is not loaded.
pub fn request_language(
    registry: &Registry,
    cmds: &mut luna_ecs::Commands,
    tag: &str,
) -> Result<String, LangError> {
    let reaches = reached(registry, tag)?;
    let e = registry.find_singleton(I18N);
    let (Some(e), Some(blob)) = (e, registry.blob_id(REQUEST_BLOB)) else {
        return Err(LangError("luna.i18n is not loaded".into()));
    };
    cmds.set_blob(e, blob, tag.as_bytes());
    Ok(reaches)
}

/// Writes a deferred request ([`request_language`]) to `I18nSettings`.
fn take_request(registry: &mut Registry) {
    let (Some(e), Some(blob)) = (
        registry.find_singleton(I18N),
        registry.blob_id(REQUEST_BLOB),
    ) else {
        return;
    };
    let Some(tag) = registry.take_blob(e, blob) else {
        return;
    };
    if let Err(e) = set_language(registry, &String::from_utf8_lossy(&tag)) {
        log::error!("luna.i18n: {e}");
    }
}

/// Lists the game's languages, English first, applied by the next `First`.
pub fn set_languages(registry: &mut Registry, tags: &[&str]) {
    luna_app::set_state_blob(registry, I18N, LANGUAGES_BLOB, tags.join("\n").into_bytes());
}

/// What fonts are named for, in a project's `[fonts]` and by [`set_fonts`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontKey {
    /// One of the languages the game lists, spelled canonically.
    Language(String),
    /// A Unicode script by its ISO 15924 code, as luna-text finds it in text (`Hani`).
    Script([u8; 4]),
}

/// Reads a key that names fonts: four letters are a Unicode script (`Hani`, `thai` is `Thai`),
/// anything else one of `languages`. Refuses an ISO 15924 code that no character's script is
/// (`Hans`), naming the scripts and the language to write instead, and a language the list
/// lacks, naming the listed one it falls back to.
pub fn font_key<S: AsRef<str>>(key: &str, languages: &[S]) -> Result<FontKey, LangError> {
    if key.len() == 4 && key.bytes().all(|c| c.is_ascii_alphabetic()) {
        let mut code = key.to_ascii_lowercase();
        code[..1].make_ascii_uppercase();
        // ICU's scripts include writing systems no character has (`Hans`, `Jpan`).
        let found = |s: &Script| {
            (CodePointMapData::<Script>::new().iter_ranges_for_value(*s))
                .next()
                .is_some()
        };
        let script = PropertyParser::<Script>::new()
            .get_strict(&code)
            .filter(found);
        let short = script.and_then(|s| PropertyNamesShort::<Script>::new().get(s));
        let write = match (short, code.as_str()) {
            (Some(s), _) if s == code => {
                return Ok(FontKey::Script(code.as_bytes().try_into().unwrap()));
            }
            (Some(s), _) => {
                return Err(LangError(format!(
                    "`{key}` names a script by an alias; write `{s}`"
                )));
            }
            (None, "Hans") => "write the script `Hani`, or the language `zh-CN`",
            (None, "Hant") => "write the script `Hani`, or the language `zh-TW`",
            (None, "Jpan") => "write the scripts `Hani`, `Hira` and `Kana`, or the language `ja`",
            (None, "Kore") => "write the scripts `Hang` and `Hani`, or the language `ko`",
            (None, _) => "write a Unicode script's code, such as `Hani`, `Arab` or `Thai`",
        };
        return Err(LangError(format!(
            "`{key}` is not a script text is found in; {write}"
        )));
    }
    let tag = lang::parse(key)?;
    let listed: Vec<&str> = languages.iter().map(AsRef::as_ref).collect();
    if listed.contains(&tag.as_str()) {
        return Ok(FontKey::Language(tag));
    }
    Err(LangError(match lang::chain(&tag, &listed)?.first() {
        Some(to) => format!(
            "`{key}` is not a language the game lists; write `{to}`, which it falls back to"
        ),
        None => format!(
            "`{key}` is not a language the game lists ({})",
            listed.join(", ")
        ),
    }))
}

/// Names `fonts` (font entities) for `key`, a listed language or a Unicode script ([`font_key`]
/// against the languages written by [`set_languages`], else those listed), in place of the fonts
/// it named before. luna-ui tries a language's fonts for characters a text's own fonts lack,
/// and a script's for that script. Refuses a key [`font_key`] refuses.
pub fn set_fonts(
    registry: &mut Registry,
    key: &str,
    fonts: &[luna_ecs::Entity],
) -> Result<(), LangError> {
    let written = state_blob(registry, I18N, LANGUAGES_BLOB).map(listed);
    let languages = written.filter(|l| !l.is_empty());
    let languages = languages.unwrap_or_else(|| self::languages(registry));
    let (language, script) = match font_key(key, &languages)? {
        FontKey::Script(s) => (0, s),
        FontKey::Language(tag) => (registry.intern(&tag).0, [0; 4]),
    };
    let old = state_blob(registry, I18N, FONTS_BLOB).unwrap_or_default();
    let mut bytes: Vec<u8> = (old.as_chunks::<16>().0.iter())
        .filter(|r| r[8..12] != language.to_le_bytes() || r[12..] != script)
        .flatten()
        .copied()
        .collect();
    for f in fonts {
        bytes.extend(f.to_bits().to_le_bytes());
        bytes.extend(language.to_le_bytes());
        bytes.extend(script);
    }
    luna_app::set_state_blob(registry, I18N, FONTS_BLOB, bytes);
    Ok(())
}
