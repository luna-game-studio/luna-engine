//! The project file, `luna.project`: the modules a game runs, the directories its native and
//! script modules are found in, its first scene, its languages and their fonts, and the settings
//! `luna.assets` applies (module singletons, importer defaults). A pack holds it as `luna.json`.
//! [`run_project`] builds the App from it and runs it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use luna_app::{App, LinkedModule, Module, ModuleError, ModuleManifest};
use luna_data::{Diagnostic, Item, Pos, Reference, Table, Value};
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
        (luna_ui_kit::UI_KIT, |app| {
            add_or_enable(app, || luna_ui_kit::UiKitModule)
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
    /// The font references as written: `@fonts/NotoSansSC-Regular.ttf#kzxwez5rts`.
    pub fonts: Vec<String>,
    /// Packed whole rather than cut to the characters of the packed string tables.
    pub full: bool,
}

/// A project file (`luna.project`): its `[project]` table, with what the other tables give. Its
/// directory is the project root, which every asset path is relative to.
#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub name: String,
    #[serde(default)]
    pub version: String,
    /// The scene loaded at start: `@path#id`, or `@path`.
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
    #[cfg_attr(
        not(target_arch = "wasm32"),
        schemars(extend("enum" = ["baseline", "x86-64-v3"]))
    )]
    pub cpu: Option<String>,
    /// The languages the game ships, BCP 47 tags, English first; when empty, English and every
    /// language a loaded string table is in.
    #[serde(default)]
    pub languages: Vec<String>,
    /// `[fonts]`: per language tag or ISO 15924 script (`Hani`), the fonts that draw its text.
    #[serde(skip)]
    pub fonts: BTreeMap<String, Fonts>,
    /// The game's own modules, its `[module."<name>"]` tables, in the form each takes in this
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
    /// The file's model, `when` tables kept: `luna.assets` applies its `[singleton."…"]` and
    /// `[importer."…"]` tables.
    #[serde(skip)]
    model: Option<Item>,
    /// The platform tags and profile of a module tool's build.
    #[serde(skip)]
    module_build: Option<ModuleBuild>,
    /// A tool's App: a module of `module_dirs` or a `[module."…"]` table that does not load is
    /// reported and left out instead of failing the App.
    #[serde(skip)]
    pub(crate) keep_going: bool,
}

#[derive(Clone, Debug)]
struct ModuleBuild {
    tags: Vec<&'static str>,
    profile: &'static str,
    package_cache: Option<PathBuf>,
}

/// The tables a project file has.
const TABLES: [&str; 5] = ["project", "singleton", "importer", "module", "fonts"];

/// Errors one per line, each as `line:col: message`.
fn lines(errors: &[Diagnostic]) -> String {
    let lines: Vec<String> = errors.iter().map(Diagnostic::to_string).collect();
    lines.join("\n")
}

/// `message` at `pos`, as `line:col: message`.
fn at(pos: Pos, message: impl Into<String>) -> String {
    Diagnostic::new(pos, message).to_string()
}

impl Project {
    /// Reads a project file's TOML ([`Project::from_item`]). Its root is the current directory
    /// until set. Errors start with their `line:col`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_text(text: &str, tags: &[&str]) -> Result<Project, String> {
        let file = luna_data::toml::parse(text).map_err(|e| lines(&e))?;
        Project::from_item(&file, tags)
    }

    /// Reads a project file's model, its `when` tables applied for `tags` and the project's own
    /// `tags`. Its root is the current directory until set. Errors start with their `line:col`,
    /// or with a JSON Pointer for a model without positions.
    pub fn from_item(file: &Item, tags: &[&str]) -> Result<Project, String> {
        Self::from_item_for(file, tags, None)
    }

    fn from_item_for(
        file: &Item,
        tags: &[&str],
        package_tags: Option<&[String]>,
    ) -> Result<Project, String> {
        let top = file.as_table().ok_or("a project file is a table")?;
        if let Some((key, _)) = top.iter().find(|(k, _)| !TABLES.contains(&k.name.as_str())) {
            let m = format!(
                "`{}` is no table of a project; its tables are `project`, `singleton`, \
                 `importer`, `module` and `fonts`",
                key.name
            );
            return Err(at(key.at, m));
        }
        let head = |file: &Item| -> Result<Project, String> {
            let Some(head) = file.as_table().and_then(|t| t.get("project")) else {
                let m = "a project file has a [project] table";
                return Err(at(Pos { line: 1, col: 1 }, m));
            };
            luna_data::from_item(head).map_err(|e| lines(&e))
        };
        // A package supplies the custom part of the active set for its build.
        let own = head(&luna_data::when::resolve(file, &[] as &[&str]).map_err(|e| lines(&e))?)?;
        let custom = package_tags.unwrap_or(&own.tags);
        let all: Vec<&str> = (tags.iter().copied())
            .chain(custom.iter().map(String::as_str))
            .collect();
        let module_sections = luna_scene::module_sections(file, &all)?;
        let resolved = luna_data::when::resolve(file, &all).map_err(|e| lines(&e))?;
        let mut project = head(&resolved)?;
        let table = resolved
            .as_table()
            .and_then(|t| t.get("project")?.as_table());
        let table = table.cloned().unwrap_or_default();
        let key_at =
            |key: &str| (table.iter().find(|(k, _)| k.name == key)).map(|(k, v)| (k.at, v.at));
        if let Some(cpu) = project.cpu.as_deref().filter(|c| !CPUS.contains(c)) {
            let message = format!("`cpu` is {}, not `{cpu}`", CPUS.join(" or "));
            return Err(at(key_at("cpu").map_or(Pos::NONE, |k| k.1), message));
        }
        if let Some(scene) = &project.main_scene {
            match Reference::parse(scene) {
                Ok(Reference::Asset { part: None, .. }) => {}
                _ => {
                    let message = format!(
                        "`main_scene` takes a scene file, \"@path#id\" or \"@path\", not \"{scene}\""
                    );
                    return Err(at(key_at("main_scene").map_or(Pos::NONE, |k| k.1), message));
                }
            }
        }
        project.module_sections = module_sections;
        project.tags = custom.to_vec();
        project.model = Some(file.clone());
        if !project.languages.is_empty() {
            let pos = key_at("languages").map_or(Pos::NONE, |k| k.0);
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
                .map_err(|e| at(pos, e.0))?;
            if tags[0] != "en" {
                let message = "`languages` starts with en, which every other language is \
                               translated from";
                return Err(at(pos, message));
            }
            project.languages = tags;
        }
        // Without a list the languages are English and the tables', which only a running App
        // knows; a font is named for a listed language.
        let listed = match project.languages.is_empty() {
            true => vec!["en".to_string()],
            false => project.languages.clone(),
        };
        if let Some(fonts) = resolved.as_table().and_then(|t| t.get("fonts")) {
            project.fonts = read_fonts(fonts, &listed)?;
        }
        Ok(project)
    }

    /// The project file's model, `when` tables kept.
    fn model(&self) -> Item {
        let empty = || Item::new(Value::Table(Table::new()));
        self.model.clone().unwrap_or_else(empty)
    }

    /// The `[module."…"]` tables as a build with feature `tags` (and the project's own) reads
    /// them.
    pub fn module_sections_for(
        &self,
        tags: &[&str],
    ) -> Result<Vec<luna_scene::ModuleSection>, String> {
        let all: Vec<&str> = (tags.iter().copied())
            .chain(self.tags.iter().map(String::as_str))
            .collect();
        luna_scene::module_sections(&self.model(), &all)
    }

    /// The project's `cpu` as a build with feature `tags` (and the project's own) reads it.
    pub fn cpu_for(&self, tags: &[&str]) -> Result<Option<String>, String> {
        Ok(Project::from_item(&self.model(), tags)?.cpu)
    }

    /// Reads the project file at `path`, which is named `luna.project`, for the build's built-in
    /// feature tags; its directory is the root. A pack (`.lpk`) is a packaged build's project
    /// instead ([`Project::from_pack`]), mapped natively rather than read into memory.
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
        #[cfg(not(target_arch = "wasm32"))]
        {
            Self::read_source(path, &luna_app::builtin_tags(), None)
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = path;
            Err("the browser reads no TOML; it runs a pack".into())
        }
    }

    /// Opens the project for the build's platform, profile and custom tags so native contract
    /// providers load with the same tags as the modules the tool builds.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn open_for_module_build(
        path: &Path,
        profile: &'static str,
        web: bool,
        package: Option<&luna_scene::Package>,
    ) -> Result<Project, String> {
        let mut tags = if web {
            vec!["web"]
        } else {
            let mut tags = luna_app::builtin_tags();
            tags.retain(|tag| !matches!(*tag, "debug" | "release"));
            tags
        };
        tags.push(profile);
        let package_tags = package.map(|p| p.tags.as_slice());
        let mut project = Self::read_source(path, &tags, package_tags)?;
        project.module_build = Some(ModuleBuild {
            tags,
            profile,
            package_cache: package.and_then(luna_scene::Package::native_module_cache),
        });
        Ok(project)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn read_source_path(path: &Path) -> Result<(), String> {
        if path.file_name().is_some_and(|n| n == "luna.project") {
            return Ok(());
        }
        Err(format!(
            "{} is no project file: a project is the file luna.project in its root directory",
            path.display()
        ))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn read_source(
        path: &Path,
        tags: &[&str],
        package_tags: Option<&[String]>,
    ) -> Result<Project, String> {
        Self::read_source_path(path)?;
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let file = luna_data::toml::parse(&text)
            .map_err(|e| format!("{}:{}", path.display(), lines(&e)))?;
        let mut project = Project::from_item_for(&file, tags, package_tags)
            .map_err(|e| format!("{}:{e}", path.display()))?;
        // `luna.project` alone names the current directory's.
        let root = path.parent().filter(|p| !p.as_os_str().is_empty());
        project.root = root.unwrap_or(Path::new(".")).to_path_buf();
        Ok(project)
    }

    /// The platform, profile and project tags for manifests and contract providers.
    pub(crate) fn active_tags(&self) -> Vec<&str> {
        let mut tags = self
            .module_build
            .as_ref()
            .map_or_else(luna_app::builtin_tags, |build| build.tags.clone());
        tags.extend(self.tags.iter().map(String::as_str));
        tags
    }

    /// The module tool keeps Web and native package builds apart from development builds.
    pub(crate) fn cache_dir(&self) -> PathBuf {
        let cache = self.root.join(".luna-cache");
        match &self.module_build {
            Some(ModuleBuild {
                package_cache: Some(package),
                ..
            }) => self.root.join(package),
            Some(build) if build.tags.contains(&"web") => cache.join("web"),
            _ => cache,
        }
    }

    /// A packaged build's project: the pack's `luna.json`, read for the build's built-in
    /// feature tags and the package's custom tags, with the pack mounted and no root to read
    /// files from.
    pub fn from_pack(bytes: impl AsRef<[u8]> + Send + Sync + 'static) -> Result<Project, String> {
        Project::packaged(luna_scene::Pack::read(bytes)?)
    }

    /// The project of `pack`, mounted, as [`Project::from_pack`] reads it.
    fn packaged(pack: luna_scene::Pack) -> Result<Project, String> {
        let entry = pack
            .get_path("luna.json")
            .ok_or("the pack holds no `luna.json`")?;
        let file = luna_data::json::parse(&String::from_utf8_lossy(entry.data));
        let file = file.map_err(|e| format!("luna.json: {}", lines(&e)))?;
        let mut project = Project::from_item(&file, &luna_app::builtin_tags())
            .map_err(|e| format!("luna.json: {e}"))?;
        project.packs = vec![pack];
        Ok(project)
    }

    /// Builds the App: adds the project's tags, `luna.scene` and `luna.assets` over the root
    /// (first, whatever their place in `modules`: other modules register data kinds with
    /// `luna.assets` as they load), each of `modules` from `linked` or else the engine's
    /// [`modules`], the modules of the `[module."…"]` tables and the native and script modules
    /// below `module_dirs`, and loads `main_scene`. `luna.assets` writes the `[singleton."…"]`
    /// tables to each module's singleton as it loads and takes the `[importer."…"]` tables as
    /// import defaults.
    pub fn app(&self, linked: &Linked) -> Result<App, String> {
        self.app_with(linked, &[])
    }

    /// [`Project::app`] with `natives`, the module crates linked into the game binary. A
    /// script module's library is named to `luna.script` before any script loads. Linked
    /// Rust modules and modules from the project load in dependency order. Each script module of a
    /// `[module."…"]` table runs in its form: natively a `compiled` one's library is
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
        // What the build links in, a contract file of anything else serves no docs.
        let mut statics: Vec<String> = (engine.iter().map(|(n, _)| n.to_string()))
            .chain(linked.iter().map(|(n, _)| n.to_string()))
            .collect();
        let app_tags = app.tags();
        let mut libraries = Vec::new();
        let mut natives_to_load = Vec::new();
        for &native in natives {
            let manifest = ModuleManifest::from_json(native.manifest, &app_tags)
                .map_err(|e| format!("a linked module's manifest: {e}"))?;
            if !self.packs.is_empty() && manifest.tooling {
                continue;
            }
            statics.push(manifest.name.clone());
            if native.entries.compiled.is_some() {
                libraries.push((native, manifest.name));
            } else {
                natives_to_load.push((native, manifest));
            }
        }
        let assets = luna_scene::AssetsModule::new(root)
            .with_project(self.model())
            .with_packs(self.packs.clone())
            .with_static_modules(statics)
            .with_contract_dir(self.cache_dir().join("contracts"))
            .with_deferred_repairs();
        let added = app
            .add_module(luna_scene::SceneModule)
            .and_then(|()| app.add_module(assets));
        added.map_err(|e| format!("adding luna.scene and luna.assets: {e}"))?;
        #[cfg(not(target_arch = "wasm32"))]
        luna_scene::set_project_schema(&app.registry, luna_scene::schema_of::<Project>());
        // A cook writes no pack whose project a game could not read.
        luna_scene::check_packed_project(&app.registry, |file, tags| {
            let tags: Vec<&str> = tags.iter().map(String::as_str).collect();
            Project::from_item(file, &tags).map(drop)
        });
        for name in &self.modules {
            if app.module(name).is_none() {
                find(name).unwrap()(&mut app).map_err(|e| format!("adding `{name}`: {e}"))?;
            }
        }
        let deferred_fonts = luna_scene::AssetsModule::prepare_startup_imports(
            &app.registry,
            self.fonts
                .values()
                .flat_map(|entry| &entry.fonts)
                .map(String::as_str),
        );
        if !self.languages.is_empty() {
            let tags: Vec<&str> = self.languages.iter().map(String::as_str).collect();
            luna_i18n::set_languages(&mut app.registry, &tags);
        }
        self.load_fonts(&mut app, &deferred_fonts, false)?;
        self.name_libraries(&mut app, &libraries)?;
        self.load_modules(&mut app, natives_to_load)?;
        luna_scene::AssetsModule::finish_startup_scan(&app.registry);
        if !deferred_fonts.is_empty() {
            self.load_fonts(&mut app, &deferred_fonts, true)?;
        }
        self.load_main_scene(&mut app)?;
        Ok(app)
    }

    /// Holds the project's fonts from startup. A font with a duplicate id waits for the scan
    /// to repair it; then its group is written in the project's order.
    fn load_fonts(
        &self,
        app: &mut App,
        deferred: &BTreeMap<&str, Option<u64>>,
        repaired: bool,
    ) -> Result<(), String> {
        let w = &mut app.registry;
        for (key, fonts) in &self.fonts {
            if repaired
                && !fonts
                    .fonts
                    .iter()
                    .any(|font| deferred.contains_key(font.as_str()))
            {
                continue;
            }
            let mut entities = Vec::new();
            for font in &fonts.fonts {
                let override_id = deferred.get(font.as_str()).copied();
                if override_id.is_some() && !repaired {
                    continue;
                }
                let loaded = match Reference::parse(font) {
                    Ok(Reference::Asset { path, id, .. }) => {
                        match override_id.unwrap_or_else(|| id.map(|id| id.bits())) {
                            Some(id) => luna_scene::load_asset(w, id, &path),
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
    /// manifest names, and natively the file of each script module of a `[module."…"]` table
    /// whose form is `compiled`, or that has Rust beside its script (a module crate, whose Rust
    /// part runs from the library in every form). A compiled module with no library in this
    /// build is named as missing, with why.
    fn name_libraries(
        &self,
        app: &mut App,
        linked: &[(LinkedModule, String)],
    ) -> Result<(), String> {
        use luna_scene::Form;
        use luna_script::{Library, add_library, set_form};
        if app.module(luna_script::MODULE).is_none() {
            return Ok(());
        }
        let tags = app.tags();
        for (library, name) in linked {
            add_library(app, name, Library::Linked(*library));
        }
        let dir = self.library_dir();
        for s in &self.module_sections {
            // One without its manifest fails as it loads.
            let Ok((_, manifest)) = self.manifest_of(s, &tags) else {
                continue;
            };
            if manifest.script.is_none() {
                continue;
            }
            let file = dir
                .as_ref()
                .map(|d| d.join(luna_scene::library_file(&s.name)));
            let in_crate = match self.packs.is_empty() {
                true => self.root.join(&s.path).join("Cargo.toml").is_file(),
                false => file.as_ref().is_some_and(|f| f.is_file()),
            };
            let has = linked.iter().any(|(_, name)| name == &s.name)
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

    /// Where the libraries of the `[module."…"]` tables are: natively below the root's
    /// [`luna_scene::library_dir`] for this build's profile, or a packaged build's `modules/`
    /// beside its pack; none on the web or for a pack read from memory.
    pub(crate) fn library_dir(&self) -> Option<PathBuf> {
        if cfg!(target_arch = "wasm32") {
            return None;
        }
        let profile = self.module_build.as_ref().map_or(
            if cfg!(debug_assertions) {
                "debug"
            } else {
                "release"
            },
            |b| b.profile,
        );
        match (&self.pack_dir, self.packs.is_empty()) {
            (_, true) => Some(self.cache_dir().join("libraries").join(profile)),
            (Some(pack), false) => Some(pack.join("modules")),
            (None, false) => None,
        }
    }

    /// The path and the manifest of the module of `section`, read for `tags`: `module.json`
    /// of its directory in [`Project::packs`] when there are any, else its `luna.module` below
    /// the root.
    pub(crate) fn manifest_of<T: AsRef<str>>(
        &self,
        section: &luna_scene::ModuleSection,
        tags: &[T],
    ) -> Result<(String, ModuleManifest), String> {
        let path = match self.packs.is_empty() {
            true => luna_scene::module_manifest_at(&self.root, section)?,
            false => {
                let path = luna_scene::module_manifest_path(section, true);
                let file = self.read(&path).map(|t| luna_data::json::parse(&t));
                let file = file.transpose().map_err(|e| format!("{path}:{}", e[0]))?;
                luna_scene::module_manifest(section, &path, file.as_ref())?;
                path
            }
        };
        Ok((path.clone(), self.manifest(&path, tags)?))
    }

    /// The manifest at `path`: TOML below the root, JSON in [`Project::packs`].
    fn manifest<T: AsRef<str>>(&self, path: &str, tags: &[T]) -> Result<ModuleManifest, String> {
        let text = self
            .read(path)
            .ok_or_else(|| format!("{path}: no such file"))?;
        let manifest = match self.packs.is_empty() {
            true => ModuleManifest::from_text(&text, tags),
            false => ModuleManifest::from_json(&text, tags),
        };
        manifest.map_err(|e| format!("{path}:{e}"))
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
            let below = |p: &&str| {
                dir.is_empty() || p.strip_prefix(dir).is_some_and(|r| r.starts_with('/'))
            };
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

    /// Loads the linked and project modules, retrying ones waiting for their dependencies.
    fn load_modules(
        &self,
        app: &mut App,
        linked: Vec<(LinkedModule, ModuleManifest)>,
    ) -> Result<(), String> {
        enum Source {
            Linked(LinkedModule),
            Project { path: String, listed: bool },
        }
        impl Source {
            fn error(&self, e: &ModuleError) -> String {
                match self {
                    Self::Linked(_) => format!("adding the linked modules: {e}"),
                    Self::Project { path, .. } => format!("loading the module `{path}`: {e}"),
                }
            }
        }

        let tags = app.tags();
        // A manifest that does not read fails the load, or with `keep_going` is reported and
        // left out.
        fn read<T>(manifest: Result<T, String>, keep_going: bool) -> Result<Option<T>, String> {
            match manifest {
                Err(e) if keep_going => {
                    eprintln!("{e}");
                    Ok(None)
                }
                m => m.map(Some),
            }
        }
        let linked_names: Vec<String> = linked.iter().map(|(_, m)| m.name.clone()).collect();
        let mut pending: Vec<_> = linked
            .into_iter()
            .map(|(module, manifest)| (Source::Linked(module), manifest))
            .collect();
        for s in &self.module_sections {
            if app.module(&s.name).is_some() || linked_names.contains(&s.name) {
                continue;
            }
            if let Some((path, manifest)) = read(self.manifest_of(s, &tags), self.keep_going)? {
                pending.push((Source::Project { path, listed: true }, manifest));
            }
        }
        let file = match self.packs.is_empty() {
            true => "luna.module",
            false => "module.json",
        };
        let mut found = Vec::new();
        for dir in &self.module_dirs {
            for path in self.files_below(dir) {
                if path.rsplit('/').next() != Some(file) {
                    continue;
                }
                let Some(manifest) = read(self.manifest(&path, &tags), self.keep_going)? else {
                    continue;
                };
                if !linked_names.contains(&manifest.name)
                    && !self.module_sections.iter().any(|s| s.name == manifest.name)
                {
                    found.push((path, manifest));
                }
            }
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        pending.extend(found.into_iter().map(|(path, m)| {
            (
                Source::Project {
                    path,
                    listed: false,
                },
                m,
            )
        }));
        while !pending.is_empty() {
            let mut failed = Vec::new();
            let before = pending.len();
            for (source, manifest) in pending {
                let result = match &source {
                    Source::Linked(module) => app.add_linked_module(*module),
                    Source::Project { path, listed } => {
                        self.load_module(app, path, &manifest, *listed)
                    }
                };
                let Err(e) = result else { continue };
                let retry = match &source {
                    Source::Linked(_) => matches!(
                        &e,
                        ModuleError::MissingDependency { .. } | ModuleError::MissingApi { .. }
                    ),
                    // A script that registered but failed to load would report a duplicate.
                    Source::Project { .. } => app.module(&manifest.name).is_none(),
                };
                if retry {
                    failed.push((source, manifest, e));
                } else if self.keep_going && matches!(source, Source::Project { .. }) {
                    eprintln!("{}", source.error(&e));
                } else {
                    return Err(source.error(&e));
                }
            }
            if failed.len() == before {
                let manifests = failed.iter().map(|(_, manifest, _)| manifest);
                if let Some(cycle) = cycle(manifests) {
                    return Err(format!(
                        "the modules require each other in a cycle: {}",
                        cycle.join(" → ")
                    ));
                }
                for (source, _, e) in &failed {
                    let why = source.error(e);
                    if matches!(source, Source::Linked(_)) || !self.keep_going {
                        return Err(why);
                    }
                    eprintln!("{why}");
                }
                break;
            }
            pending = failed
                .into_iter()
                .map(|(source, m, _)| (source, m))
                .collect();
        }
        Ok(())
    }

    /// Loads the module of `manifest`, at `path`: a script module through `luna.script`, else a
    /// native one from its library, which for a module crate a `[module."…"]` table lists
    /// (`listed`) is in the tables' library directory, and else beside the manifest.
    fn load_module(
        &self,
        app: &mut App,
        path: &str,
        manifest: &ModuleManifest,
        listed: bool,
    ) -> Result<String, ModuleError> {
        let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
        let name = &manifest.name;
        if manifest.tooling && !self.packs.is_empty() {
            return Err(ModuleError::Denied(format!(
                "a pack cannot load tooling module `{name}`"
            )));
        }
        if manifest.script.is_some() && manifest.library.is_some() {
            return Err(ModuleError::Failed(format!(
                "the manifest of `{name}` names both `script`, a script module's entry file, and \
                 `library`, a native module's library; a module is one or the other"
            )));
        }
        if manifest.script.is_some() {
            if self.packs.is_empty() {
                return luna_script::load(app, self.root.join(path));
            }
            let prefix = if dir.is_empty() {
                String::new()
            } else {
                format!("{dir}/")
            };
            let files: Vec<(String, String)> = self
                .files_below(dir)
                .into_iter()
                .filter_map(|p| Some((p.strip_prefix(&prefix)?.to_string(), self.read(&p)?)))
                .collect();
            let files = files.iter().map(|(p, t)| (p.as_str(), t.as_str()));
            let json = self
                .read(path)
                .ok_or_else(|| ModuleError::Failed(format!("{path}: no manifest")))?;
            return luna_script::load_files(app, &json, files);
        }
        if listed {
            let Some(library) = self.library_dir() else {
                return Err(ModuleError::Failed(format!(
                    "`{name}` is a module crate, and this build links in no library of it"
                )));
            };
            let library = library.join(luna_scene::library_file(name));
            // Checked before the library opens: on a CPU without its level it would fault.
            if let Some(why) = luna_scene::library_cpu_refused(&library) {
                return Err(ModuleError::Failed(format!("`{name}`: {why}")));
            }
            let at = self.root.join(dir);
            return app.load_hot_module_with(library, manifest.clone(), &at);
        }
        let Some(stem) = &manifest.library else {
            return Err(ModuleError::Failed(format!(
                "the manifest of `{name}` names neither `script`, a script module's entry file, \
                 nor `library`, a native module's library"
            )));
        };
        let (prefix, ext) = (
            std::env::consts::DLL_PREFIX,
            std::env::consts::DLL_EXTENSION,
        );
        let library = [format!("{prefix}{stem}.{ext}"), format!("{stem}.{ext}")]
            .into_iter()
            .map(|f| self.root.join(dir).join(f))
            .find(|f| self.packs.is_empty() && f.is_file());
        match library {
            Some(library) => {
                app.load_hot_module_with(library, manifest.clone(), &self.root.join(dir))
            }
            None => Err(ModuleError::Failed(format!(
                "`{name}`: no library `{prefix}{stem}.{ext}` or `{stem}.{ext}` beside its manifest"
            ))),
        }
    }

    /// Loads `main_scene`, when there is one, as a new live tree: the file the project's index
    /// or a mounted pack holds for its id, or else its path.
    fn load_main_scene(&self, app: &mut App) -> Result<(), String> {
        let Some(scene) = &self.main_scene else {
            return Ok(());
        };
        let (path, id) = match Reference::parse(scene) {
            Ok(Reference::Asset {
                path,
                id,
                part: None,
            }) => (path, id),
            _ => return Err(format!("`main_scene` takes a scene file, not `{scene}`")),
        };
        let found = id.and_then(|id| luna_scene::asset_path(&app.registry, id.bits()));
        let path = found.unwrap_or(path);
        app.invoke("scene.load", serde_json::json!({ "path": path }))
            .map(drop)
            .map_err(|e| format!("loading the main scene `{path}`: {e}"))
    }
}

/// The entries of a `[fonts]` table: per key, a script or one of `languages`
/// ([`luna_i18n::font_key`], kept as it reads it), an array of font references, or a table of
/// `fonts` (that array) and `full`.
fn read_fonts(fonts: &Item, languages: &[String]) -> Result<BTreeMap<String, Fonts>, String> {
    let Some(table) = fonts.as_table() else {
        return Err(at(fonts.at, "[fonts] is a table of languages and scripts"));
    };
    let refs = |v: &Item| match &v.value {
        Value::Array(list) => (list.iter())
            .map(|f| match f.as_str().map(Reference::parse) {
                Some(Ok(Reference::Asset { .. })) => f.as_str().map(str::to_string),
                _ => None,
            })
            .collect::<Option<Vec<String>>>(),
        _ => None,
    };
    let mut out = BTreeMap::new();
    for (key, value) in table.iter() {
        let wrong = || {
            let message = format!(
                "`{}` takes an array of font references ([\"@fonts/…\"]) or a table of \
                 `fonts` and `full`",
                key.name
            );
            at(key.at, message)
        };
        let fonts = match &value.value {
            Value::Table(fields) => {
                let mut fonts = Fonts::default();
                for (k, v) in fields.iter() {
                    match (k.name.as_str(), &v.value) {
                        ("fonts", _) => fonts.fonts = refs(v).ok_or_else(wrong)?,
                        ("full", Value::Bool(b)) => fonts.full = *b,
                        _ => {
                            let message = format!(
                                "`{}` takes `fonts` and `full`, not `{}`",
                                key.name, k.name
                            );
                            return Err(at(k.at, message));
                        }
                    }
                }
                fonts
            }
            _ => Fonts {
                fonts: refs(value).ok_or_else(wrong)?,
                full: false,
            },
        };
        let key = match luna_i18n::font_key(&key.name, languages) {
            Ok(luna_i18n::FontKey::Language(tag)) => tag,
            Ok(luna_i18n::FontKey::Script(s)) => String::from_utf8_lossy(&s).into_owned(),
            Err(e) => return Err(at(key.at, e.0)),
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

/// A cycle among the waiting modules, with the first name repeated at the end.
fn cycle<'a>(modules: impl Iterator<Item = &'a ModuleManifest>) -> Option<Vec<&'a str>> {
    let modules: Vec<_> = modules.collect();
    let index: BTreeMap<_, _> = modules
        .iter()
        .enumerate()
        .map(|(i, m)| (m.name.as_str(), i))
        .collect();
    let edges: Vec<Vec<usize>> = modules
        .iter()
        .map(|m| {
            m.requires
                .keys()
                .filter_map(|name| index.get(name.as_str()).copied())
                .collect()
        })
        .collect();
    // 0 unvisited, 1 on the search path, 2 done.
    let mut state = vec![0; modules.len()];
    for start in 0..modules.len() {
        if state[start] != 0 {
            continue;
        }
        let mut path = vec![(start, edges[start].iter())];
        state[start] = 1;
        while let Some((at, next)) = path.last_mut() {
            let Some(&to) = next.next() else {
                state[*at] = 2;
                path.pop();
                continue;
            };
            match state[to] {
                0 => {
                    state[to] = 1;
                    path.push((to, edges[to].iter()));
                }
                1 => {
                    return Some(
                        path.iter()
                            .skip_while(|(i, _)| *i != to)
                            .map(|(i, _)| modules[*i].name.as_str())
                            .chain(std::iter::once(modules[to].name.as_str()))
                            .collect(),
                    );
                }
                _ => {}
            }
        }
    }
    None
}
