//! The project file, `project.luna`: the modules a game runs, the directories its native and
//! script modules are found in, its first scene, its languages and their fonts, and the settings
//! `luna.assets` applies (module singletons, importer defaults). [`run_project`] builds the App
//! from it and runs it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use luna_app::{App, LinkedModule, Module, ModuleError, ModuleManifest};
use serde::Deserialize;

/// Adds a module or plugin linked into the binary, or enables it again if it was disabled.
pub type AddModule = fn(&mut App) -> Result<(), ModuleError>;

/// A game's own static modules and plugins by name, how a project's `modules` names them; they
/// come before the engine's [`modules`], so a game may also replace one of those.
pub type Linked<'a> = [(&'a str, AddLinked<'a>)];

/// Adds one of a game's own static modules or plugins ([`Linked`]).
pub type AddLinked<'a> = &'a dyn Fn(&mut App) -> Result<(), ModuleError>;

fn add_or_enable<M: Module>(app: &mut App, make: impl FnOnce() -> M) -> Result<(), ModuleError> {
    let module = make();
    let name = module.manifest().name;
    match app.module(&name) {
        Some(_) => app.enable_module(&name),
        None => app.add_module(module),
    }
}

/// The engine's static modules, by name: `luna.physics` adds `luna.scene` first when it is
/// missing, and `luna.ui` adds `luna.i18n`; `luna.assets` has the project root `assets`,
/// `luna.renderer` the default config (the main window), `luna.agent_link` the default port.
/// [`run_project`] and the C API's `luna_app_add_module` add modules from this table.
pub fn modules() -> &'static [(&'static str, AddModule)] {
    use luna_physics_module::{PhysicsModule, hair::PhysicsHairModule};
    &[
        ("luna.scene", |app| {
            add_or_enable(app, || luna_scene::SceneModule)
        }),
        ("luna.assets", |app| {
            add_or_enable(app, luna_scene::AssetsModule::default)
        }),
        ("luna.logic", |app| {
            add_or_enable(app, || luna_logic::LogicModule)
        }),
        ("luna.resource", |app| {
            add_or_enable(app, luna_resource::ResourceModule::default)
        }),
        ("luna.platform", |app| {
            add_or_enable(app, || luna_platform_module::PlatformModule)
        }),
        ("luna.renderer", |app| {
            add_or_enable(app, || {
                luna_renderer::RendererModule::new(luna_renderer::RendererConfig::default())
            })
        }),
        ("luna.render_import", |app| {
            add_or_enable(app, || luna_renderer::RenderImportModule)
        }),
        ("luna.physics", |app| {
            if app.module(luna_scene::SCENE).is_none() {
                app.add_module(luna_scene::SceneModule)?;
            }
            add_or_enable(app, PhysicsModule::default)
        }),
        ("luna.physics_hair", |app| {
            add_or_enable(app, PhysicsHairModule::default)
        }),
        ("luna.i18n", |app| {
            add_or_enable(app, luna_i18n::I18nModule::default)
        }),
        ("luna.ui", |app| {
            // The language is chosen before the UI builds its text.
            if app.module(luna_i18n::I18N).is_none() {
                app.add_module(luna_i18n::I18nModule::default())?;
            }
            add_or_enable(app, luna_ui::UiModule::default)
        }),
        ("luna.ui_import", |app| {
            add_or_enable(app, || luna_ui::UiImportModule)
        }),
        ("luna.video", |app| {
            add_or_enable(app, || luna_video::VideoModule)
        }),
        ("luna.script", |app| {
            add_or_enable(app, || luna_script::ScriptHost)
        }),
        ("luna.agent_link", |app| {
            add_or_enable(app, luna_agent_link::AgentLink::default)
        }),
    ]
}

/// The CPU levels native module libraries are built for.
const CPUS: [&str; 2] = ["baseline", "x86-64-v3"];

/// A language's or a script's fonts in the project's `[fonts]`: an array of font references, or
/// a table of `fonts` and `full`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fonts {
    /// The font references as written: `@fonts/NotoSansSC-Regular.ttf`.
    pub fonts: Vec<String>,
    /// Packed whole rather than cut to the characters of the packed string tables.
    pub full: bool,
}

/// A project file (`project.luna`, kind `project`). Its directory is the project root, which
/// every asset path is relative to.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub name: String,
    #[serde(default)]
    pub version: String,
    /// The scene loaded at start: `@path#id`.
    #[serde(default)]
    pub main_scene: Option<String>,
    /// Static modules and plugins linked into the binary, by name, in load order.
    #[serde(default)]
    pub modules: Vec<String>,
    /// Directories, relative to the root, below which native and script module manifests are
    /// found and loaded.
    #[serde(default)]
    pub module_dirs: Vec<String>,
    /// Feature tags added to the built-in ones.
    #[serde(default)]
    pub tags: Vec<String>,
    /// The x86-64 level native module libraries are built for: `baseline` (the default) or
    /// `x86-64-v3` (AVX2, FMA, BMI2), which only such a CPU runs.
    #[serde(default)]
    pub cpu: Option<String>,
    /// The languages the game ships, BCP 47 tags, English first; when empty, English and every
    /// language a loaded string table is in.
    #[serde(default)]
    pub languages: Vec<String>,
    /// `[fonts]`: per language tag or ISO 15924 script (`Hani`), the fonts that draw its text.
    #[serde(skip)]
    pub fonts: BTreeMap<String, Fonts>,
    /// The game's own modules, its `[module <name>]` sections, in the form each takes in this
    /// build.
    #[serde(skip)]
    pub module_sections: Vec<luna_scene::ModuleSection>,
    /// The project root.
    #[serde(skip)]
    pub root: PathBuf,
    /// The packs of a packaged build, oldest first: the App mounts them instead of reading the
    /// root's files, and module manifests and scripts are read from them.
    #[serde(skip)]
    pub packs: Vec<luna_scene::Pack>,
    /// The directory of a packaged build's pack file, whose `modules/` holds the libraries of
    /// its compiled modules; none for a pack read from memory, as on the web.
    #[serde(skip)]
    pub pack_dir: Option<PathBuf>,
    /// The file's text: `luna.assets` applies its `[singleton]` and `[importer]` sections.
    #[serde(skip)]
    text: String,
    /// The target a module-tool App reads project files for, and the native library profile.
    #[serde(skip)]
    module_build: Option<ModuleBuild>,
    /// A tool's App: a module of `module_dirs` or a `[module]` section that does not load is
    /// reported and left out instead of failing the App.
    #[serde(skip)]
    pub(crate) keep_going: bool,
}

#[derive(Clone, Debug)]
struct ModuleBuild {
    profile: &'static str,
    tags: Vec<&'static str>,
}

impl Project {
    /// Reads a project file's text, `[when]` sections applied for `tags` and the project's own
    /// `tags`. Its root is the current directory until set. Errors start with their
    /// `line:col`.
    pub fn from_text(text: &str, tags: &[&str]) -> Result<Project, String> {
        let doc = luna_format::parse(text).map_err(|e| e.to_string())?;
        let Some(head) = doc.sections.first().filter(|s| s.kind == "project") else {
            return Err("a project file starts with `[project]`".into());
        };
        let header = |doc: &luna_format::Document| -> Result<Project, String> {
            let only = luna_format::Document {
                sections: doc.sections[..1].to_vec(),
            };
            luna_format::from_document(&only).map_err(|e| e.to_string())
        };
        let own = header(&luna_format::Document {
            sections: vec![head.clone()],
        })?;
        let all: Vec<&str> = tags
            .iter()
            .copied()
            .chain(own.tags.iter().map(String::as_str))
            .collect();
        let module_sections = luna_scene::module_sections(&doc, &all)?;
        let doc = doc.resolve(&all);
        for s in &doc.sections[1..] {
            let named =
                matches!(s.kind.as_str(), "singleton" | "importer" | "module") && s.name.is_some();
            if !named && (s.kind != "fonts" || s.name.is_some()) {
                let message = format!(
                    "`[{}]` is not a section of a project; it has `[singleton <module>]`, \
                     `[importer <importer>]`, `[module <module>]` and `[fonts]`",
                    s.kind
                );
                return Err(at(s.span, message));
            }
        }
        let mut project = header(&doc)?;
        if let Some(cpu) = project.cpu.as_deref().filter(|c| !CPUS.contains(c)) {
            let line = doc.sections[0].lines.iter().rfind(|l| l.key == "cpu");
            let span = line.map_or(doc.sections[0].span, |l| l.span);
            let message = format!("`cpu` is {}, not `{cpu}`", CPUS.join(" or "));
            return Err(at(span, message));
        }
        project.module_sections = module_sections;
        project.tags = own.tags;
        project.text = text.to_string();
        if !project.languages.is_empty() {
            let line = doc.sections[0].lines.iter().find(|l| l.key == "languages");
            let span = line.map_or(doc.sections[0].span, |l| l.span);
            // Canonical case is taken (`zh-cn`); Chinese is named by its region only (`zh-CN`).
            let spelled = |t: &String| {
                let tag = luna_app::lang::parse(t)?;
                match luna_app::lang::spelling(&tag)? {
                    s if s == tag => Ok(tag),
                    s => Err(luna_app::lang::LangError(format!(
                        "write the language as {s}"
                    ))),
                }
            };
            let tags = (project.languages.iter())
                .map(spelled)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| at(span, e.0))?;
            if tags[0] != "en" {
                let message = "`languages` starts with en, which every other language is \
                               translated from";
                return Err(at(span, message.into()));
            }
            project.languages = tags;
        }
        // Without a list the languages are English and the tables', which only a running App
        // knows; a font is named for a listed language.
        let listed = match project.languages.is_empty() {
            true => vec!["en".to_string()],
            false => project.languages.clone(),
        };
        for s in doc.sections.iter().filter(|s| s.kind == "fonts") {
            project.fonts.extend(read_fonts(s, &listed)?);
        }
        Ok(project)
    }

    /// The `[module]` sections as a build with feature `tags` (and the project's own) reads
    /// them.
    pub fn module_sections_for(
        &self,
        tags: &[&str],
    ) -> Result<Vec<luna_scene::ModuleSection>, String> {
        let doc = luna_format::parse(&self.text).map_err(|e| e.to_string())?;
        let all: Vec<&str> = (tags.iter().copied())
            .chain(self.tags.iter().map(String::as_str))
            .collect();
        luna_scene::module_sections(&doc, &all)
    }

    /// The project's `cpu` as a build with feature `tags` (and the project's own) reads it.
    pub fn cpu_for(&self, tags: &[&str]) -> Result<Option<String>, String> {
        Ok(Project::from_text(&self.text, tags)?.cpu)
    }

    /// Reads the project file at `path` for the build's built-in feature tags; its directory is
    /// the root. A pack (`.lpk`) is a packaged build's project instead ([`Project::from_pack`]),
    /// mapped natively rather than read into memory.
    pub fn open(path: impl AsRef<Path>) -> Result<Project, String> {
        let path = path.as_ref();
        #[cfg(not(target_arch = "wasm32"))]
        if path.extension().is_some_and(|e| e == "lpk") {
            let pack = luna_scene::Pack::map(path);
            let mut project = pack
                .and_then(Project::packaged)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            project.pack_dir = Some(path.parent().unwrap_or(Path::new("")).to_path_buf());
            return Ok(project);
        }
        Self::read_project(path, &luna_app::builtin_tags())
    }

    /// Reads the source project for the platform and profile a tool builds. The native App
    /// still loads any shared libraries used to write contracts from that profile.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn open_for_module_build(
        path: &Path,
        profile: &'static str,
        web: bool,
    ) -> Result<Project, String> {
        let tags = if web {
            vec!["web", profile]
        } else {
            let mut tags = luna_app::builtin_tags();
            tags.retain(|tag| !matches!(*tag, "debug" | "release"));
            tags.push(profile);
            tags
        };
        let mut project = Self::read_project(path, &tags)?;
        project.module_build = Some(ModuleBuild { profile, tags });
        Ok(project)
    }

    fn read_project(path: &Path, tags: &[&str]) -> Result<Project, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let mut project =
            Project::from_text(&text, tags).map_err(|e| format!("{}:{e}", path.display()))?;
        project.root = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .to_path_buf();
        Ok(project)
    }

    /// The built-in and project tags the App uses for its files.
    pub(crate) fn active_tags(&self) -> Vec<&str> {
        let mut tags = self
            .module_build
            .as_ref()
            .map_or_else(luna_app::builtin_tags, |b| b.tags.clone());
        tags.extend(self.tags.iter().map(String::as_str));
        tags
    }

    /// A packaged build's project: the pack's `project.luna`, read for the build's built-in
    /// feature tags, with the pack mounted and no root to read files from.
    pub fn from_pack(bytes: impl AsRef<[u8]> + Send + Sync + 'static) -> Result<Project, String> {
        Project::packaged(luna_scene::Pack::read(bytes)?)
    }

    /// The project of `pack`, mounted, as [`Project::from_pack`] reads it.
    fn packaged(pack: luna_scene::Pack) -> Result<Project, String> {
        let text = pack
            .get_path("project.luna")
            .map(|e| String::from_utf8_lossy(e.data).into_owned())
            .ok_or("the pack holds no `project.luna`")?;
        let mut project = Project::from_text(&text, &luna_app::builtin_tags())
            .map_err(|e| format!("project.luna:{e}"))?;
        project.packs = vec![pack];
        Ok(project)
    }

    /// Builds the App: adds the project's tags, `luna.scene` and `luna.assets` over the root
    /// (first, whatever their place in `modules`: other modules register data kinds with
    /// `luna.assets` as they load), each of `modules` from `linked` or else the engine's
    /// [`modules`], the modules of the `[module]` sections and the native and script modules
    /// below `module_dirs`, and loads `main_scene`. `luna.assets` writes the `[singleton]`
    /// sections to each module's singleton as it loads and takes the `[importer]` sections as
    /// import defaults.
    pub fn app(&self, linked: &Linked) -> Result<App, String> {
        self.app_with(linked, &[])
    }

    /// [`Project::app`] with `natives`, the module crates linked into this binary.
    /// Their compiled libraries are named to `luna.script` before it loads scripts. Linked
    /// Rust modules and modules from the project load in dependency order. Each script module of a
    /// `[module]` section runs in its form: natively a `compiled` one's library is
    /// [`luna_scene::library_file`] below [`luna_scene::library_dir`] (beside a packaged
    /// build's pack, in `modules/`), and one that is missing or does not link leaves the module
    /// interpreted, which `script.list` reports.
    pub fn app_with(&self, linked: &Linked, natives: &[LinkedModule]) -> Result<App, String> {
        let engine = modules();
        let find = |name: &str| {
            let game = linked.iter().find(|(n, _)| *n == name).map(|(_, f)| *f);
            game.or_else(|| {
                let f = engine.iter().find(|(n, _)| *n == name)?;
                Some(&f.1 as AddLinked)
            })
        };
        if let Some(name) = self.modules.iter().find(|n| find(n).is_none()) {
            let mut names: Vec<&str> = linked.iter().map(|(n, _)| *n).collect();
            for (n, _) in engine {
                if !names.contains(n) {
                    names.push(n);
                }
            }
            return Err(format!(
                "no module `{name}` is linked into this binary; these are: {}",
                names.join(", ")
            ));
        }
        let mut app = App::new();
        if !self.packs.is_empty() {
            app.set_pack_docs(self.pack_operations());
        }
        luna_app::set_tags(&mut app.registry, &self.active_tags());
        let root = self.root.to_string_lossy();
        let assets = luna_scene::AssetsModule::new(root)
            .with_project(self.text.clone())
            .with_packs(self.packs.clone());
        let added = app
            .add_module(luna_scene::SceneModule)
            .and_then(|()| app.add_module(assets));
        added.map_err(|e| format!("adding luna.scene and luna.assets: {e}"))?;
        // A cook writes no pack whose project a game could not read.
        luna_scene::check_packed_project(&app.registry, |text, tags| {
            let tags: Vec<&str> = tags.iter().map(String::as_str).collect();
            Project::from_text(text, &tags).map(drop)
        });
        for name in &self.modules {
            if app.module(name).is_none() {
                find(name).unwrap()(&mut app).map_err(|e| format!("adding `{name}`: {e}"))?;
            }
        }
        self.languages_and_fonts(&mut app)?;
        let mut libraries = Vec::new();
        let mut modules = Vec::new();
        let tags = app.tags();
        for &module in natives {
            if !self.packs.is_empty() {
                let manifest = ModuleManifest::from_text(module.manifest, &tags)
                    .map_err(|e| format!("a linked module's manifest: {e}"))?;
                if manifest.tooling {
                    continue;
                }
            }
            if module.entries.compiled.is_some() {
                libraries.push(module);
            } else {
                modules.push(module);
            }
        }
        self.name_libraries(&mut app, &libraries)?;
        self.load_modules(&mut app, &modules)?;
        self.load_main_scene(&mut app)?;
        Ok(app)
    }

    /// Writes `languages` and `[fonts]` to `luna.i18n`, each font loaded through `luna.assets`
    /// and so held from the start.
    fn languages_and_fonts(&self, app: &mut App) -> Result<(), String> {
        let w = &mut app.registry;
        if !self.languages.is_empty() {
            let tags: Vec<&str> = self.languages.iter().map(String::as_str).collect();
            luna_i18n::set_languages(w, &tags);
        }
        for (key, fonts) in &self.fonts {
            let mut entities = Vec::new();
            for font in &fonts.fonts {
                let loaded = match luna_format::Value::parse_one(font) {
                    Ok(luna_format::Value::Asset { path, id, .. }) => {
                        match id.and_then(|id| luna_format::AssetId::parse(&id).ok()) {
                            Some(id) => luna_scene::load_asset(w, id.bits(), &path),
                            None => luna_scene::load_path(w, &path),
                        }
                    }
                    _ => Err("not a font reference".into()),
                };
                let e = loaded.map_err(|e| format!("loading `{font}` of `[fonts]` {key}: {e}"))?;
                entities.push(e);
            }
            luna_i18n::set_fonts(w, key, &entities).map_err(|e| format!("`[fonts]` {key}: {e}"))?;
        }
        Ok(())
    }

    /// Builds the App with `natives` ([`Project::app_with`]), adds the agent link (natively on
    /// `LUNA_MCP_PORT` when set) and natively the docs server unless the environment turns it
    /// off, and runs it on the platform loop ([`run`](crate::run)).
    pub fn run(&self, linked: &Linked, natives: &[LinkedModule]) -> Result<(), String> {
        let mut app = self.app_with(linked, natives)?;
        app.add_module(agent_link())
            .map_err(|e| format!("adding the agent link: {e}"))?;
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(docs) = luna_docs_http::DocsHttp::from_env() {
            app.add_module(docs)
                .map_err(|e| format!("adding the docs server: {e}"))?;
        }
        crate::run(app).map_err(|e| e.to_string())
    }

    /// Names to `luna.script` each module library: those of `linked` by the module their
    /// manifest names, and natively the file of each script module of a `[module]` section
    /// whose form is `compiled`, or that has Rust beside its script (a module crate, whose Rust
    /// part runs from the library in every form). A compiled module with no library in this
    /// build is named as missing. A compiled module whose library does not link runs on
    /// the script backend.
    fn name_libraries(&self, app: &mut App, linked: &[LinkedModule]) -> Result<(), String> {
        use luna_scene::Form;
        use luna_script::{Library, add_library, set_form};
        if app.module(luna_script::MODULE).is_none() {
            return Ok(());
        }
        let tags = app.tags();
        let mut named = Vec::new();
        for l in linked {
            let manifest = ModuleManifest::from_text(l.manifest, &tags)
                .map_err(|e| format!("a linked module library's manifest: {e}"))?;
            add_library(app, &manifest.name, Library::Linked(*l));
            named.push(manifest.name);
        }
        let dir = self.library_dir();
        for s in &self.module_sections {
            if self.script_entry(&s.path, &tags).is_none() {
                continue;
            }
            let file = dir
                .as_ref()
                .map(|d| d.join(luna_scene::library_file(&s.name)));
            let in_crate = match self.packs.is_empty() {
                true => self
                    .root
                    .join(&s.path)
                    .with_file_name("Cargo.toml")
                    .is_file(),
                false => file.as_ref().is_some_and(|f| f.is_file()),
            };
            let has = named.contains(&s.name)
                || match file {
                    Some(file) if s.form == Form::Compiled || in_crate => {
                        add_library(app, &s.name, Library::File(file));
                        true
                    }
                    _ => false,
                };
            if !has && s.form == Form::Compiled {
                let why = "the library is not linked into this build";
                add_library(app, &s.name, Library::Missing(why.into()));
            }
            if has && s.form != Form::Compiled {
                set_form(app, &s.name, luna_script::Form::Interpreted)?;
            }
        }
        Ok(())
    }

    /// Where the libraries of the `[module]` sections are: the project's library cache, a
    /// Web build's host libraries for writing contracts, or `modules/` beside a pack.
    pub(crate) fn library_dir(&self) -> Option<PathBuf> {
        if cfg!(target_arch = "wasm32") {
            return None;
        }
        let default = if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        };
        let build = self.module_build.as_ref();
        let profile = build.map_or(default, |b| b.profile);
        match (&self.pack_dir, self.packs.is_empty()) {
            (_, true) if build.is_some_and(|b| b.tags.contains(&"web")) => {
                Some(self.root.join(".luna-cache/web/libraries").join(profile))
            }
            (_, true) => Some(luna_scene::library_dir(&self.root, profile)),
            (Some(pack), false) => Some(pack.join("modules")),
            (None, false) => None,
        }
    }

    /// The script of the manifest at `path`, if it has one: its `script`, else `<stem>.js`
    /// beside it, or a `<stem>.ts` without it, which `luna.script` refuses with what to do
    /// instead.
    fn script_entry(&self, path: &str, tags: &[String]) -> Option<String> {
        let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
        let stem = file.strip_suffix(".luna").unwrap_or(file);
        let manifest = ModuleManifest::from_text(&self.read(path)?, tags).ok();
        let entries = match manifest.and_then(|m| m.script) {
            Some(script) => vec![script],
            None => [".js", ".ts"].map(|ext| format!("{stem}{ext}")).to_vec(),
        };
        let at = |entry: &String| match dir {
            "" => entry.clone(),
            dir => format!("{dir}/{entry}"),
        };
        entries.into_iter().find(|e| self.read(&at(e)).is_some())
    }

    /// The operations the packs hold, as `(module, JSON)` from `docs/<module>.json`, oldest
    /// pack first, so a newer pack's take the place of an older one's.
    fn pack_operations(&self) -> Vec<(String, String)> {
        let entries = self.packs.iter().flat_map(|p| p.entries());
        let operations = entries.filter(|e| e.kind == "docs").filter_map(|e| {
            let module = e.path.strip_prefix("docs/")?.strip_suffix(".json")?;
            Some((
                module.to_string(),
                String::from_utf8_lossy(e.data).into_owned(),
            ))
        });
        operations.collect()
    }

    /// The text of the project file `path`: from the newest of [`Project::packs`] holding it
    /// when there are any, else read below the root.
    fn read(&self, path: &str) -> Option<String> {
        if !self.packs.is_empty() {
            let found = self.packs.iter().rev().find_map(|p| p.get_path(path));
            return found.map(|e| String::from_utf8_lossy(e.data).into_owned());
        }
        std::fs::read_to_string(self.root.join(path)).ok()
    }

    /// The files below `dir`: from [`Project::packs`] when there are any, else found below the
    /// root.
    fn files_below(&self, dir: &str) -> Vec<String> {
        let dir = dir.trim_end_matches('/');
        if !self.packs.is_empty() {
            let below = |p: &&str| p.strip_prefix(dir).is_some_and(|r| r.starts_with('/'));
            let mut found: Vec<String> = (self.packs.iter())
                .flat_map(|p| {
                    p.entries()
                        .map(|e| e.path)
                        .filter(below)
                        .map(str::to_string)
                })
                .collect();
            found.sort();
            found.dedup();
            return found;
        }
        fn walk(root: &Path, dir: &str, out: &mut Vec<String>) {
            for item in std::fs::read_dir(root.join(dir))
                .into_iter()
                .flatten()
                .flatten()
            {
                let path = format!("{dir}/{}", item.file_name().to_string_lossy());
                if item.file_type().is_ok_and(|t| t.is_dir()) {
                    walk(root, &path, out);
                } else {
                    out.push(path);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.root, dir, &mut out);
        out
    }

    /// Loads linked Rust modules and the modules named in `[module]` or found in
    /// `module_dirs`. Modules waiting for a dependency are retried while some load.
    fn load_modules(&self, app: &mut App, linked: &[LinkedModule]) -> Result<(), String> {
        enum Pending {
            Linked(LinkedModule),
            File(String, String, bool),
        }

        impl Pending {
            fn manifest(&self) -> &str {
                match self {
                    Self::Linked(module) => module.manifest,
                    Self::File(_, text, _) => text,
                }
            }

            fn error(&self, e: &ModuleError) -> String {
                match self {
                    Self::Linked(_) => format!("adding the linked modules: {e}"),
                    Self::File(path, _, _) => format!("loading the module `{path}`: {e}"),
                }
            }
        }

        // The kind and name of a manifest's first section.
        let header = |text: &str| {
            let first = luna_format::parse(text).ok()?.sections.into_iter().next()?;
            Some((first.kind, first.name))
        };
        let linked_names: Vec<_> = linked
            .iter()
            .filter_map(|m| header(m.manifest).and_then(|(_, name)| name))
            .collect();
        let mut pending: Vec<_> = linked.iter().copied().map(Pending::Linked).collect();
        for s in &self.module_sections {
            if app.module(&s.name).is_some() || linked_names.contains(&s.name) {
                continue;
            }
            let text = (self.read(&s.path))
                .ok_or_else(|| format!("`[module {}]`: no manifest `{}`", s.name, s.path))?;
            let named = header(&text).and_then(|(_, n)| n);
            if named.as_deref() != Some(s.name.as_str()) {
                return Err(format!(
                    "`[module {}]` names `{}`, the manifest of `{}`",
                    s.name,
                    s.path,
                    named.as_deref().unwrap_or("no module")
                ));
            }
            pending.push(Pending::File(s.path.clone(), text, true));
        }
        let listed = |name: &Option<String>| {
            name.as_ref().is_some_and(|name| {
                linked_names.contains(name) || self.module_sections.iter().any(|s| &s.name == name)
            })
        };
        let mut found = Vec::new();
        for dir in &self.module_dirs {
            for path in self.files_below(dir) {
                let Some(text) = path.ends_with(".luna").then(|| self.read(&path)).flatten() else {
                    continue;
                };
                match header(&text) {
                    Some((kind, name)) if kind == "module" && !listed(&name) => {
                        found.push((path, text, false))
                    }
                    _ => {}
                }
            }
        }
        found.sort();
        pending.extend(
            found
                .into_iter()
                .map(|(path, text, listed)| Pending::File(path, text, listed)),
        );
        while !pending.is_empty() {
            let mut failed = Vec::new();
            let before = pending.len();
            for module in pending {
                let result = match &module {
                    Pending::Linked(linked) => app.add_linked_module(*linked),
                    Pending::File(path, text, listed) => self.load_module(app, path, text, *listed),
                };
                let Err(e) = result else {
                    continue;
                };
                let retry = match &module {
                    Pending::Linked(_) => match &e {
                        ModuleError::MissingDependency { .. } | ModuleError::MissingApi { .. } => {
                            true
                        }
                        _ => return Err(module.error(&e)),
                    },
                    Pending::File(_, text, _) => {
                        // A file already registered with an error would report a duplicate on retry.
                        let name = header(text).and_then(|(_, name)| name);
                        !name.is_some_and(|name| app.module(&name).is_some())
                    }
                };
                if retry {
                    failed.push((module, e));
                } else if self.keep_going {
                    eprintln!("{}", module.error(&e));
                } else {
                    return Err(module.error(&e));
                }
            }
            if failed.len() == before
                && let Some(cycle) = cycle(failed.iter().map(|(m, _)| m.manifest()), &app.tags())
            {
                return Err(format!(
                    "the modules {} require each other in a cycle: {}",
                    cycle[..cycle.len() - 1].join(", "),
                    cycle.join(" → ")
                ));
            }
            if failed.len() == before {
                for (module, e) in &failed {
                    let why = module.error(e);
                    if matches!(module, Pending::Linked(_)) || !self.keep_going {
                        return Err(why);
                    }
                    eprintln!("{why}");
                }
                break;
            }
            pending = failed.into_iter().map(|(m, _)| m).collect();
        }
        Ok(())
    }

    /// Loads the module of the manifest at `path` with `text`: a script module through
    /// `luna.script`, else a native one from its library, which for a module crate a
    /// `[module]` section lists (`listed`) is in the sections' library directory, and else
    /// beside the manifest.
    fn load_module(
        &self,
        app: &mut App,
        path: &str,
        text: &str,
        listed: bool,
    ) -> Result<String, ModuleError> {
        let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
        let stem = file.strip_suffix(".luna").unwrap_or(file);
        let tags = app.tags();
        if let Some(entry) = self.script_entry(path, &tags) {
            if self.packs.is_empty() {
                return luna_script::load(app, self.root.join(path));
            }
            let prefix = format!("{dir}/");
            let files: Vec<(String, String)> = self
                .files_below(dir)
                .into_iter()
                .filter_map(|p| Some((p.strip_prefix(&prefix)?.to_string(), self.read(&p)?)))
                .collect();
            let files = files.iter().map(|(p, t)| (p.as_str(), t.as_str()));
            return luna_script::load_files(app, text, &entry, files);
        }
        if listed {
            let name = ModuleManifest::from_text(text, &tags).map_or(String::new(), |m| m.name);
            let Some(library) = self.library_dir() else {
                return Err(ModuleError::Failed(format!(
                    "`{name}` is a module crate, and this build links in no library of it"
                )));
            };
            let library = library.join(luna_scene::library_file(&name));
            // Checked before the library opens: on a CPU without its level it would fault.
            if let Some(why) = luna_scene::library_cpu_refused(&library) {
                return Err(ModuleError::Failed(format!("`{name}`: {why}")));
            }
            return app.load_hot_module_with(library, text, &self.root.join(dir));
        }
        let (prefix, ext) = (
            std::env::consts::DLL_PREFIX,
            std::env::consts::DLL_EXTENSION,
        );
        let library = [format!("{prefix}{stem}.{ext}"), format!("{stem}.{ext}")]
            .into_iter()
            .map(|f| self.root.join(dir).join(f))
            .find(|f| self.packs.is_empty() && f.is_file());
        match library {
            Some(library) => app.load_hot_module(library),
            None => Err(ModuleError::Failed(format!(
                "no library `{prefix}{stem}.{ext}` and no script `{stem}.js` beside it; \
                 its manifest names module `{}`",
                ModuleManifest::from_text(text, &tags).map_or("?".into(), |m| m.name)
            ))),
        }
    }

    /// Loads `main_scene`, when there is one, as a new live tree: the file the project's index
    /// or a mounted pack holds for its id, or else its path.
    fn load_main_scene(&self, app: &mut App) -> Result<(), String> {
        let Some(scene) = &self.main_scene else {
            return Ok(());
        };
        let bad = || format!("`main_scene` takes a scene file, `@path#id`, not `{scene}`");
        let (path, id) = match luna_format::Value::parse_one(scene) {
            Ok(luna_format::Value::Asset {
                path,
                id: Some(id),
                part: None,
            }) => (path, id),
            _ => return Err(bad()),
        };
        let id = luna_format::AssetId::parse(&id).map_err(|_| bad())?.bits();
        let path = luna_scene::asset_path(&app.registry, id).unwrap_or(path);
        app.invoke("scene.load", serde_json::json!({ "path": path }))
            .map(drop)
            .map_err(|e| format!("loading the main scene `{path}`: {e}"))
    }
}

/// `message` at `span`, as `line:col: message`.
fn at(span: luna_format::Span, message: String) -> String {
    let e = luna_format::Error {
        line: span.line,
        col: span.col,
        message,
    };
    e.to_string()
}

/// The entries of a `[fonts]` section: per key, a script or one of `languages`
/// ([`luna_i18n::font_key`], kept as it reads it), an array of font references, or a table of
/// `fonts` (that array) and `full`.
fn read_fonts(
    s: &luna_format::Section,
    languages: &[String],
) -> Result<BTreeMap<String, Fonts>, String> {
    use luna_format::{Op, Value};
    let refs = |v: &Value| match v {
        Value::List(l) if l.iter().all(|f| matches!(f, Value::Asset { .. })) => {
            Some(l.iter().map(Value::to_text).collect())
        }
        _ => None,
    };
    let mut out = BTreeMap::new();
    for line in &s.lines {
        let key = &line.key;
        let wrong = || {
            let message = format!(
                "`{key}` takes an array of font references (`[@fonts/…]`) or a table of \
                 `fonts` and `full`"
            );
            at(line.span, message)
        };
        let Op::Set(value) = &line.op else {
            return Err(wrong());
        };
        let fonts = match value {
            Value::Map(fields) => {
                let mut fonts = Fonts::default();
                for (k, v) in fields {
                    match (k.as_str(), v) {
                        ("fonts", v) => fonts.fonts = refs(v).ok_or_else(wrong)?,
                        ("full", Value::Bool(b)) => fonts.full = *b,
                        _ => {
                            let message = format!("`{key}` takes `fonts` and `full`, not `{k}`");
                            return Err(at(line.span, message));
                        }
                    }
                }
                fonts
            }
            v => Fonts {
                fonts: refs(v).ok_or_else(wrong)?,
                full: false,
            },
        };
        let key = match luna_i18n::font_key(key, languages) {
            Ok(luna_i18n::FontKey::Language(tag)) => tag,
            Ok(luna_i18n::FontKey::Script(s)) => String::from_utf8_lossy(&s).into_owned(),
            Err(e) => return Err(at(line.span, e.0)),
        };
        out.insert(key, fonts);
    }
    Ok(out)
}

/// Natively the port comes from `LUNA_MCP_PORT`; in the browser from the page's `?luna_mcp=`.
fn agent_link() -> luna_agent_link::AgentLink {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(port) = std::env::var("LUNA_MCP_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
    {
        return luna_agent_link::AgentLink { port };
    }
    luna_agent_link::AgentLink::default()
}

/// Reads the project file at `path` and runs it ([`Project::run`]) with the game's own
/// modules `linked`.
pub fn run_project(path: impl AsRef<Path>, linked: &Linked) -> Result<(), String> {
    Project::open(path)?.run(linked, &[])
}

/// A cycle of `[requires]` among the manifests of `pending` (path, text, …), read for `tags`:
/// its module names, the first again at the end. A depth-first walk that visits each module
/// once: one on the walk's path met again closes a cycle.
fn cycle<'a>(pending: impl Iterator<Item = &'a str>, tags: &[String]) -> Option<Vec<String>> {
    let manifests: Vec<ModuleManifest> = pending
        .filter_map(|text| ModuleManifest::from_text(text, tags).ok())
        .collect();
    let index = |name: &str| manifests.iter().position(|m| m.name == name);
    let requires: Vec<Vec<usize>> = (manifests.iter())
        .map(|m| m.requires.iter().filter_map(|r| index(&r.name)).collect())
        .collect();
    // 0 unvisited, 1 on the path, 2 done.
    let mut state = vec![0u8; manifests.len()];
    for start in 0..manifests.len() {
        if state[start] != 0 {
            continue;
        }
        let mut path = vec![start];
        let mut next = vec![0usize];
        state[start] = 1;
        while let (Some(&at), Some(k)) = (path.last(), next.last_mut()) {
            let Some(&to) = requires[at].get(*k) else {
                state[at] = 2;
                path.pop();
                next.pop();
                continue;
            };
            *k += 1;
            match state[to] {
                0 => {
                    state[to] = 1;
                    path.push(to);
                    next.push(0);
                }
                1 => {
                    let from = path.iter().position(|&p| p == to).unwrap();
                    let mut names: Vec<String> = path[from..]
                        .iter()
                        .map(|&p| manifests[p].name.clone())
                        .collect();
                    names.push(manifests[to].name.clone());
                    return Some(names);
                }
                _ => {}
            }
        }
    }
    None
}
