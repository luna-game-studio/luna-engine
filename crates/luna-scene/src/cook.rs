//! Cooking: a package (kind `package`) describes one build, and [`cook`] turns the project into
//! that build's pack. Its roots (the project's `main_scene`, the package's `include` and the
//! assets its `include_paths` match) and everything they reference become binary scenes;
//! files its `include_paths` match that are no asset ship raw; the project file, the module
//! manifests below its `module_dirs` and of its `[module]` sections and their sources (and
//! docs, when `docs` lists languages) ship as text, and a native package's compiled modules'
//! libraries beside the pack. With `docs`, each enabled module's operations ship as `docs/<module>.json`, and
//! its translations into each other language listed as `docs/<module>.<lang>.json`. Sources,
//! import descriptions, presets and settings never ship.

use std::collections::HashSet;
use std::path::Path;

use luna_ecs::Registry;
use luna_format::{Document, Op, Section, Value};
use serde::Deserialize;

use crate::assets::{ASSETS, PROJECT_BLOB};
use crate::database::{self, Shared, find, has_id, lock, read, read_doc};
use crate::index::is_source;
use crate::pack::{PackEntry, write_pack};
use crate::scene::{AssetId, refs_in, save};

/// A package file (kind `package`): one build of the project.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    /// The header's name (`web`).
    pub name: String,
    /// `linux`, `windows`, `macos` or `web`.
    pub platform: String,
    /// `debug` or `release`.
    pub profile: String,
    /// Custom feature tags.
    #[serde(default)]
    pub tags: Vec<String>,
    /// References (`@path#id`) to roots beyond the project's `main_scene`.
    #[serde(default)]
    pub include: Vec<String>,
    /// Globs of project paths to ship: assets with what they reference, other files raw.
    #[serde(default)]
    pub include_paths: Vec<String>,
    /// Globs of project paths never shipped; they win over everything else.
    #[serde(default)]
    pub exclude_paths: Vec<String>,
    /// The languages whose docs the pack carries, English first (`[en, zh-CN]`): the docs of
    /// the modules below the project's `module_dirs`, every enabled module's operations and, for
    /// each other language, their translations. None when left out.
    #[serde(default)]
    pub docs: Vec<String>,
    /// Where the pack is written, relative to the project root.
    pub output: String,
    /// The file's text: its `[importer]` sections replace the project's while cooking, and its
    /// `[singleton]` sections add to the project's in the pack.
    #[serde(skip)]
    text: String,
}

impl Package {
    /// Reads a package file's text, `[when]` sections applied for the package's own tags.
    /// Errors start with their `line:col`.
    pub fn from_text(text: &str) -> Result<Package, String> {
        let doc = luna_format::parse(text).map_err(|e| e.to_string())?;
        let Some(head) = doc.sections.first().filter(|s| s.kind == "package") else {
            return Err("a package file starts with `[package <name>]`".into());
        };
        let header = |s: &Section| -> Result<Package, String> {
            let only = Document {
                sections: vec![s.clone()],
            };
            luna_format::from_document(&only).map_err(|e| e.to_string())
        };
        let own = header(head)?;
        let at = |span: luna_format::Span, m: String| {
            let e = luna_format::Error {
                line: span.line,
                col: span.col,
                message: m,
            };
            e.to_string()
        };
        if !["linux", "windows", "macos", "web"].contains(&own.platform.as_str()) {
            let m = format!(
                "`platform` is linux, windows, macos or web, not `{}`",
                own.platform
            );
            return Err(at(head.span, m));
        }
        if !["debug", "release"].contains(&own.profile.as_str()) {
            let m = format!("`profile` is debug or release, not `{}`", own.profile);
            return Err(at(head.span, m));
        }
        let doc = doc.resolve(&own.feature_tags());
        for s in doc.sections.iter().skip(1) {
            if !matches!(s.kind.as_str(), "singleton" | "importer") || s.name.is_none() {
                let m = format!(
                    "`[{}]` is not a section of a package; it has `[importer <importer>]` and \
                     `[singleton <module>]`",
                    s.kind
                );
                return Err(at(s.span, m));
            }
        }
        let mut package = header(&doc.sections[0])?;
        // Spelled as the docs' file names spell it, so `zh-Hans` is not packed as nothing.
        for lang in &package.docs {
            let spelled = luna_app::lang::spelling(lang);
            if spelled.as_ref().is_ok_and(|s| s == lang) {
                continue;
            }
            let line = doc.sections[0].lines.iter().rfind(|l| l.key == "docs");
            let m = match spelled {
                Ok(s) => format!("`docs` lists `{lang}`: write `{s}`"),
                Err(e) => format!("`docs` lists `{lang}`: {e}"),
            };
            return Err(at(line.map_or(head.span, |l| l.span), m));
        }
        package.text = text.to_string();
        Ok(package)
    }

    /// The feature tags active while cooking: `web`, or `native` and the platform's; the
    /// profile; the custom tags.
    pub fn feature_tags(&self) -> Vec<String> {
        let mut tags = match self.platform.as_str() {
            "web" => vec!["web".to_string()],
            os => vec!["native".to_string(), os.to_string()],
        };
        tags.push(self.profile.clone());
        tags.extend(self.tags.iter().cloned());
        tags
    }
}

/// A cooked package: the pack's bytes, the sources whose importer ran (none when the import
/// cache held them all), and for a native package the libraries of its compiled modules, which
/// ship beside the pack in `modules/`: each file's name there and where it is now.
#[derive(Debug)]
pub struct Cooked {
    pub pack: Vec<u8>,
    pub imported: Vec<String>,
    pub libraries: Vec<(String, std::path::PathBuf)>,
}

/// Whether `path` matches `glob`: `*` any characters but `/`, `?` one of them, `**` any
/// characters, and `**/` also no directory at all.
pub(crate) fn glob(glob: &str, path: &str) -> bool {
    fn at(g: &[u8], p: &[u8]) -> bool {
        match g {
            [] => p.is_empty(),
            [b'*', b'*', rest @ ..] => {
                let zero_dirs = rest.strip_prefix(b"/").is_some_and(|r| at(r, p));
                zero_dirs || (0..=p.len()).any(|i| at(rest, &p[i..]))
            }
            [b'*', rest @ ..] => (0..=p.len())
                .take_while(|&i| i == 0 || p[i - 1] != b'/')
                .any(|i| at(rest, &p[i..])),
            [b'?', rest @ ..] => p.first().is_some_and(|&c| c != b'/') && at(rest, &p[1..]),
            [c, rest @ ..] => p.first() == Some(c) && at(rest, &p[1..]),
        }
    }
    at(glob.as_bytes(), path.as_bytes())
}

/// Cooks `package` from the project of `luna.assets` in `registry` into a pack, with the
/// package's feature tags active and its `[importer]` sections in place of the project's;
/// the App's tags are put back after. Imports reuse the import cache's entries whose key
/// matches. `operations` (by module; `asset.pack` hands the enabled modules' when the package
/// lists docs languages) ship as `docs/<module>.json`, each the JSON list of the module's
/// entries, and `translations` (module, language, the module's translations keyed by entry id)
/// as `docs/<module>.<lang>.json`, with sorted keys.
pub fn cook(
    registry: &mut Registry,
    package: &Package,
    operations: &[(String, Vec<luna_app::DocEntry>)],
    translations: &[(String, String, serde_json::Value)],
) -> Result<Cooked, String> {
    let db = database::get(registry).ok_or("luna.assets is not loaded")?;
    let before = luna_app::tags(registry);
    luna_app::set_tags(registry, &package.feature_tags());
    lock(&db).package = Some(package.text.clone());
    let cooked = cook_in(registry, &db, package, operations, translations);
    lock(&db).package = None;
    luna_app::set_tags(registry, &before);
    cooked
}

/// The value of header line `key` of `doc`.
fn header_value<'a>(doc: &'a Document, key: &str) -> Option<&'a Value> {
    let line = doc.sections.first()?.lines.iter().find(|l| l.key == key)?;
    match &line.op {
        Op::Set(v) => Some(v),
        _ => None,
    }
}

/// `.luna` text in canonical form.
fn canonical(path: &str, text: &str) -> Result<String, String> {
    let doc = luna_format::parse(text).map_err(|e| format!("{path}:{e}"))?;
    Ok(luna_format::write(&doc))
}

fn cook_in(
    registry: &mut Registry,
    db: &Shared,
    package: &Package,
    operations: &[(String, Vec<luna_app::DocEntry>)],
    translations: &[(String, String, serde_json::Value)],
) -> Result<Cooked, String> {
    let tags = luna_app::tags(registry);
    let project = luna_app::state_blob(registry, ASSETS, PROJECT_BLOB).unwrap_or_default();
    let project = String::from_utf8_lossy(project).into_owned();
    let project_doc = match project.is_empty() {
        true => Document::default(),
        false => luna_format::parse(&project).map_err(|e| format!("project.luna:{e}"))?,
    };
    let resolved = project_doc.resolve(&tags);
    let excluded = |p: &str| package.exclude_paths.iter().any(|g| glob(g, p));
    let included = |p: &str| package.include_paths.iter().any(|g| glob(g, p));
    let (root, files) = {
        let d = lock(db);
        (d.root.clone(), d.index.files().clone())
    };

    let mut entries = Vec::new();
    let mut roots = Vec::new();
    let reference = |v: &Value, key| {
        let r = crate::luna_text::asset_ref(v, key)?;
        Ok::<_, String>((r.id, r.path))
    };
    if let Some(v) = header_value(&resolved, "main_scene") {
        roots.push(reference(v, "main_scene").map_err(|m| format!("project.luna: {m}"))?);
    }
    for r in &package.include {
        let v = Value::parse_one(r).map_err(|e| format!("package `include`: {e}"))?;
        roots.push(reference(&v, "include").map_err(|m| format!("package `include`: {m}"))?);
    }
    for (path, e) in &files {
        if !included(path) || excluded(path) {
            continue;
        }
        if !is_source(path) {
            if has_id(registry, &e.kind) && !matches!(e.kind.as_str(), "import" | "preset") {
                roots.push((e.id, path.clone()));
            }
            continue;
        }
        match lock(db).index.id(path) {
            Some(id) => roots.push((id, path.clone())),
            None => entries.push(PackEntry {
                id: 0,
                kind: "raw".into(),
                path: path.clone(),
                data: read(&root, path).map_err(|e| e.to_string())?,
            }),
        }
    }

    let mut seen = HashSet::new();
    let mut imported = Vec::new();
    while let Some((id, hint)) = roots.pop() {
        if !seen.insert(id) {
            continue;
        }
        let path = lock(db).path_of(id).map(str::to_string);
        let path = path
            .or_else(|| (!hint.is_empty()).then_some(hint))
            .ok_or_else(|| format!("no file of the project has the id {}", AssetId { id }))?;
        if excluded(&path) {
            continue;
        }
        let (kind, scene) = if is_source(&path) {
            let (scene, ran) = cook_import(registry, db, id, &path)?;
            if ran {
                imported.push(path.clone());
            }
            ("import".to_string(), scene)
        } else {
            let bytes = read(&root, &path).map_err(|e| e.to_string())?;
            let (kind, file) = database::read_entity_file(&path, &String::from_utf8_lossy(&bytes))?;
            let scene = read_doc(registry, &file).map_err(|errors| {
                let lines: Vec<String> = errors.iter().map(|e| format!("{path}:{e}")).collect();
                lines.join("\n")
            })?;
            (kind.to_string(), scene)
        };
        for r in refs_in(&scene).map_err(|e| format!("{path}: {e}"))? {
            if let Some(to) = database::used(registry, r.id, &r.part) {
                roots.push((to.id, to.path));
            }
            roots.push((r.id, r.path));
        }
        entries.push(PackEntry {
            id,
            kind,
            path,
            data: scene,
        });
    }

    let text = |path: &str, text: String, kind: &str| PackEntry {
        id: 0,
        kind: kind.into(),
        path: path.into(),
        data: text.into_bytes(),
    };
    if !project.is_empty() {
        // The header and its `[when]` sections, then the singleton sections of the project and
        // the package's; importer defaults are for cooking only.
        let header = project_doc.sections.iter().skip(1);
        let header = header.take_while(|s| s.kind == "when").cloned();
        let mut doc = Document {
            sections: project_doc
                .sections
                .iter()
                .take(1)
                .cloned()
                .chain(header)
                .collect(),
        };
        doc.sections.extend(sections_of(&project_doc, "singleton"));
        doc.sections.extend(sections_of(&project_doc, "module"));
        let package_doc = luna_format::parse(&package.text).unwrap_or_default();
        doc.sections.extend(sections_of(&package_doc, "singleton"));
        entries.push(text("project.luna", luna_format::write(&doc), "project"));
    }
    let dirs: Vec<String> = match header_value(&resolved, "module_dirs") {
        Some(Value::List(l)) => l
            .iter()
            .filter_map(|v| match v {
                Value::Str(s) | Value::Word(s) => Some(s.trim_end_matches('/').to_string()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    // The project's own modules ship with the files of their manifests' directories.
    let sections = crate::modules::module_sections(&project_doc, &tags)
        .map_err(|e| format!("project.luna:{e}"))?;
    let mut dirs = dirs;
    let module_dir =
        |s: &crate::ModuleSection| s.path.rsplit_once('/').map_or("", |(d, _)| d).to_string();
    // A module whose manifest is at the root ships its manifest and the files it reads alone.
    let mut own = Vec::new();
    for s in &sections {
        match module_dir(s).as_str() {
            "" => {
                own.push(s.path.clone());
                // Cooking is native: the web build reads no project files.
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let read = luna_tsc::sources(&Path::new(&root).join(&s.path));
                    own.extend(read.into_iter().flat_map(|r| r.files).map(|(p, _)| p));
                }
            }
            dir => dirs.push(dir.to_string()),
        }
    }
    let in_dirs = |p: &str| {
        own.iter().any(|o| o == p)
            || dirs.iter().any(|d| {
                d.is_empty()
                    || p.strip_prefix(d.as_str())
                        .is_some_and(|r| r.starts_with('/'))
            })
    };
    // A native build carries the library of each compiled module, and of each module crate
    // of Rust and TypeScript, whose Rust part runs from it in every form; the web build links
    // them in.
    let mut libraries = Vec::new();
    for s in sections.iter().filter(|_| package.platform != "web") {
        let manifest = Path::new(&root).join(&s.path);
        let dir = manifest.parent().unwrap_or(Path::new(""));
        let in_crate = dir.join("Cargo.toml").is_file();
        if s.form != crate::Form::Compiled && !in_crate {
            continue;
        }
        let file = crate::library_file(&s.name);
        let from = crate::library_dir(Path::new(&root), &package.profile).join(&file);
        let build = match package.profile.as_str() {
            "release" => "luna-module build --release",
            _ => "luna-module build",
        };
        if !from.is_file() {
            return Err(format!(
                "`{}` ships compiled, and its library {} is not built: run `{build}`",
                s.name,
                from.display(),
            ));
        }
        // A compiled script module's library must be of its files as they are.
        #[cfg(not(target_arch = "wasm32"))]
        if s.form == crate::Form::Compiled
            && ["ts", "js"]
                .iter()
                .any(|e| manifest.with_extension(e).is_file())
        {
            let contracts = Path::new(&root).join(".luna-cache/contracts");
            library_fits(&s.name, &manifest, &from, &contracts).map_err(|why| {
                format!(
                    "`{}` ships compiled, and its library {} {why}: run `{build}`",
                    s.name,
                    from.display()
                )
            })?;
        }
        libraries.push((file, from));
    }
    for (path, e) in files.iter().filter(|(p, _)| in_dirs(p) && !excluded(p)) {
        let ships = match e.kind.as_str() {
            "module" | "api" => true,
            _ => path.ends_with(".ts") || path.ends_with(".js"),
        };
        if !ships {
            continue;
        }
        let bytes = read(&root, path).map_err(|e| e.to_string())?;
        let body = String::from_utf8_lossy(&bytes).into_owned();
        entries.push(match e.kind.as_str() {
            "" => text(path, body, "raw"),
            kind => text(path, canonical(path, &body)?, kind),
        });
    }
    for (module, list) in operations {
        let json = serde_json::to_string(list).map_err(|e| e.to_string())?;
        entries.push(text(&format!("docs/{module}.json"), json, "docs"));
    }
    for (module, lang, table) in translations {
        let path = format!("docs/{module}.{lang}.json");
        entries.push(text(&path, table.to_string(), "docs"));
    }
    let mut paths = HashSet::new();
    entries.retain(|e| paths.insert(e.path.clone()));
    imported.sort();
    Ok(Cooked {
        pack: write_pack(entries),
        imported,
        libraries,
    })
}

/// Whether the library at `file` holds script module `module` as its manifest at `manifest`
/// and its files are now, typed against the contract files in `contracts`: why not.
#[cfg(not(target_arch = "wasm32"))]
fn library_fits(
    module: &str,
    manifest: &Path,
    file: &Path,
    contracts: &Path,
) -> Result<(), String> {
    let lib = luna_app::NativeLibrary::open(file).map_err(|e| format!("does not open: {e}"))?;
    let description = lib.compiled().ok_or("has no compiled functions")?;
    let description: serde_json::Value = serde_json::from_slice(description)
        .map_err(|e| format!("has a description that does not parse: {e}"))?;
    if description["module"] != module {
        return Err(format!("was built for module {}", description["module"]));
    }
    let ours = luna_tsc::fingerprint_at(manifest, Some(contracts))?;
    if description["fingerprint"] != format!("{ours:016x}").as_str() {
        return Err(
            "is stale: it was built from other files or contracts than the module's".into(),
        );
    }
    Ok(())
}

/// The binary scene of the import of source `path` (asset `id`) for the active tags, and
/// whether an importer ran.
fn cook_import(
    registry: &mut Registry,
    db: &Shared,
    id: u64,
    path: &str,
) -> Result<(Vec<u8>, bool), String> {
    let root = lock(db).root.clone();
    if !Path::new(&root).join(path).is_file() {
        // shortcut: a source imported from bytes the binary carries has no file to import
        // again with the package's settings, so its asset ships as loaded; give such sources
        // files if one needs per-package settings.
        let e = find(registry, id)
            .ok_or_else(|| format!("`{path}` is neither a file nor an imported asset"))?;
        return Ok((save(registry, e).map_err(|e| e.to_string())?, false));
    }
    crate::import::cook(registry, db, path).map_err(|e| e.to_string())
}

/// The sections of `doc` after the header whose kind is `kind`, each with the `[when]` sections
/// after it.
fn sections_of(doc: &Document, kind: &str) -> Vec<Section> {
    let mut keep = false;
    let mut out = Vec::new();
    for s in doc.sections.iter().skip(1) {
        if s.kind != "when" {
            keep = s.kind == kind;
        }
        if keep {
            out.push(s.clone());
        }
    }
    out
}
