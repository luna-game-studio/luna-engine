//! What the tests share: projects on disk, Apps over them, modules that ship tables, and the
//! warnings and errors logged on the test's thread.

#![allow(dead_code)]

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use luna_app::{App, Module, ModuleContext, ModuleError, ModuleManifest, StringsFile};
use luna_ecs::Registry;
use luna_i18n::I18nModule;
use luna_scene::{AssetsModule, SceneModule};

/// A fresh project named after `test` holding `files`.
pub fn project(test: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("i18n-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    write(&root, files);
    root
}

pub fn write(root: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
}

/// An App over the project at `root` with `luna.i18n`, the system's languages English.
pub fn app(root: &Path) -> App {
    luna_i18n::testing::set_system_languages(&["en-US"]);
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    app.add_module(I18nModule::default()).unwrap();
    app
}

/// An App over a fresh project holding `files`.
pub fn app_with(test: &str, files: &[(&str, &str)]) -> App {
    app(&project(test, files))
}

/// Switches to `tag` and runs a frame.
pub fn switch(app: &mut App, tag: &str) {
    luna_i18n::set_language(&mut app.registry, tag).unwrap();
    app.update();
}

pub fn text(registry: &Registry, key: &str) -> String {
    luna_i18n::text(registry, key, luna_i18n::Args::default())
}

/// A static module named `name` whose tables are files.
pub struct Tables {
    pub name: &'static str,
    pub files: Vec<PathBuf>,
}

impl Module for Tables {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(self.name, "1.0.0")
    }
    fn load(&mut self, _: &mut ModuleContext) -> Result<(), ModuleError> {
        Ok(())
    }
    fn strings(&self) -> Vec<StringsFile> {
        self.files.iter().cloned().map(StringsFile::File).collect()
    }
}

thread_local! {
    static LOGGED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

struct ThreadLog;

impl log::Log for ThreadLog {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Warn
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            LOGGED.with(|l| l.borrow_mut().push(record.args().to_string()));
        }
    }
    fn flush(&self) {}
}

static LOGGER: ThreadLog = ThreadLog;

/// Starts collecting what this thread logs from now on.
pub fn start_log() {
    let _ = log::set_logger(&LOGGER).map(|()| log::set_max_level(log::LevelFilter::Warn));
    LOGGED.with(|l| l.borrow_mut().clear());
}

/// What this thread logged since the last call, or since [`start_log`].
pub fn logged() -> Vec<String> {
    LOGGED.with(|l| std::mem::take(&mut *l.borrow_mut()))
}
