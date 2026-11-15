//! Where a script module's files come from (its directory, or files handed over in memory: the
//! web build has no file system), and the program they make: every file the entry reaches,
//! transformed, with its imports checked and resolved.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use oxc_sourcemap::SourceMap;

use crate::transform::{Rewrite, Throw, ToolMap, author, remap, tool_map, transform_with};

#[derive(Clone)]
pub(crate) enum Source {
    Dir(PathBuf),
    /// Text by path relative to the module's directory.
    Files(Arc<BTreeMap<String, String>>),
}

impl Source {
    /// The file at `path`, relative to the module's directory.
    pub(crate) fn read(&self, path: &str) -> Result<String, String> {
        match self {
            Source::Dir(dir) => {
                let p = dir.join(path);
                std::fs::read_to_string(&p).map_err(|e| format!("cannot read {}: {e}", p.display()))
            }
            Source::Files(files) => files
                .get(path)
                .cloned()
                .ok_or_else(|| format!("the module has no file `{path}`")),
        }
    }

    fn has(&self, path: &str) -> bool {
        match self {
            Source::Dir(dir) => dir.join(path).is_file(),
            Source::Files(files) => files.contains_key(path),
        }
    }

    /// The file a relative import of `name` from `base` names: the path itself, or with `.ts`
    /// or `.js` added, or a `.js` path's `.ts` file, as TypeScript editors resolve them.
    fn relative(&self, base: &str, name: &str) -> Result<String, String> {
        let mut parts: Vec<&str> = base.split('/').collect();
        parts.pop();
        for p in name.split('/') {
            match p {
                "." | "" => {}
                ".." => {
                    parts
                        .pop()
                        .ok_or("the import leaves the module's directory")?;
                }
                p => parts.push(p),
            }
        }
        let path = parts.join("/");
        let ts = path.strip_suffix(".js").map(|p| format!("{p}.ts"));
        let candidates = [
            Some(path.clone()),
            Some(format!("{path}.ts")),
            Some(format!("{path}.js")),
            ts,
        ];
        let found = candidates.into_iter().flatten().find(|p| self.has(p));
        found.ok_or_else(|| format!("the module has no file `{path}`"))
    }
}

/// The module only contract modules import: the runtime's handle maker.
pub(crate) const CONTRACT_RUNTIME: &str = "luna:contract";

/// A script module's JavaScript: its files and the contract modules they import.
pub(crate) struct Program {
    /// JavaScript by module name: files by their path, contract modules by their module's name.
    code: HashMap<String, String>,
    /// Where each import leads: (importing file, specifier) to module name.
    links: HashMap<(String, String), String>,
    /// Per file, by path: its source map when its JavaScript is not the file as written, and
    /// its `throw` statements.
    maps: Vec<(String, Option<SourceMap<'static>>, Vec<Throw>)>,
    /// The source maps the tools that made the module's `.js` files left for them, by path.
    tools: HashMap<String, ToolMap>,
    /// Why the first such map that could not be had is ignored, with its file.
    pub(crate) map_error: Option<String>,
    /// The module's files as written, by path, in the order they were read.
    pub(crate) sources: Vec<(String, String)>,
    /// `Math`'s transcendental functions are `luna.math`'s: its module's manifest says
    /// `determinism = "platform"`, or the module ships compiled.
    pub(crate) platform: bool,
    /// The module ships compiled: `**` is `Math.pow`.
    compiled: bool,
}

/// A failing import's text: the file, the specifier and why.
fn refused(path: &str, name: &str, why: &str) -> String {
    format!("{path} imports `{name}`: {why}")
}

impl Program {
    /// Reads and transforms `entry` and every file it reaches. An import is `luna`, a relative
    /// path inside the module's directory, or a module name, whose contract module `contract`
    /// generates or refuses. In a `platform` module a file with `**` is an error; in one that
    /// ships `compiled`, `**` is `Math.pow` and both use `luna.math`. Code built from a string
    /// (`eval`, `Function`) is an error with its position.
    pub(crate) fn build(
        source: &Source,
        entry: &str,
        platform: bool,
        compiled: bool,
        mut contract: impl FnMut(&str) -> Result<String, String>,
    ) -> Result<Program, String> {
        let mut program = Program {
            code: HashMap::new(),
            links: HashMap::new(),
            maps: Vec::new(),
            tools: HashMap::new(),
            map_error: None,
            sources: Vec::new(),
            platform: platform || compiled,
            compiled: compiled && !platform,
        };
        let mut queue = vec![entry.to_string()];
        while let Some(path) = queue.pop() {
            if program.code.contains_key(&path) {
                continue;
            }
            let text = source.read(&path)?;
            let t = transform_with(&path, &text, &[], program.compiled)?;
            if let Some(why) = &t.from_string {
                return Err(why.clone());
            }
            if let (true, Some(url)) = (path.ends_with(".js"), &t.map_url) {
                let beside = |url: &str| {
                    let file = source.relative(&path, url);
                    let outside = format!("`{url}` is not a file in the module's directory");
                    let file = file.map_err(|_| outside)?;
                    Ok((source.read(&file)?, file))
                };
                match tool_map(url, beside) {
                    Ok((map, file)) => {
                        let from = file.unwrap_or_else(|| path.clone());
                        program.tools.insert(path.clone(), (map, from));
                    }
                    Err(why) => {
                        program.map_error.get_or_insert(format!("{path}: {why}"));
                    }
                }
            }
            program.sources.push((path.clone(), text));
            if let (true, Some((line, col))) = (platform, t.power) {
                return Err(format!(
                    "a `platform` module computes powers with `Math.pow`, which is luna.math's \
                     there; `**` is the engine's, which rounds differently between engines\n    \
                     at {path}:{line}:{col}"
                ));
            }
            for name in t.imports {
                let target = if name == "luna" {
                    name.clone()
                } else if name.starts_with("./") || name.starts_with("../") {
                    let file = source.relative(&path, &name);
                    let file = file.map_err(|why| refused(&path, &name, &why))?;
                    queue.push(file.clone());
                    file
                } else {
                    if !program.code.contains_key(&name) {
                        let js = contract(&name).map_err(|why| refused(&path, &name, &why))?;
                        program.code.insert(name.clone(), js);
                        let runtime = (name.clone(), CONTRACT_RUNTIME.to_string());
                        program.links.insert(runtime, CONTRACT_RUNTIME.into());
                    }
                    name.clone()
                };
                program.links.insert((path.clone(), name), target);
            }
            program.maps.push((path.clone(), t.map, t.throws));
            program.code.insert(path, t.code);
        }
        Ok(program)
    }

    /// Transforms the files `plans` names again with a module library's rewrites; they import
    /// the runtime's glue.
    pub(crate) fn relink(&mut self, plans: &HashMap<String, Vec<Rewrite>>) -> Result<(), String> {
        for (path, plan) in plans {
            let Some((_, text)) = self.sources.iter().find(|(p, _)| p == path) else {
                continue;
            };
            let t = transform_with(path, text, plan, self.compiled)?;
            self.maps.retain(|(p, ..)| p != path);
            self.maps.push((path.clone(), t.map, t.throws));
            self.code.insert(path.clone(), t.code);
            let glue = (path.clone(), CONTRACT_RUNTIME.to_string());
            self.links.insert(glue, CONTRACT_RUNTIME.into());
        }
        Ok(())
    }

    /// Gives module `name`, which a file imports, the JavaScript `code`.
    pub(crate) fn set_code(&mut self, name: &str, code: String) {
        self.code.insert(name.to_string(), code);
    }

    /// The JavaScript of module `name`.
    pub(crate) fn code(&self, name: &str) -> Option<&str> {
        self.code.get(name).map(String::as_str)
    }

    /// The module an import of `name` from `base` resolved to.
    pub(crate) fn link(&self, base: &str, name: &str) -> Option<&str> {
        let key = (base.to_string(), name.to_string());
        self.links.get(&key).map(String::as_str)
    }

    /// `text` with positions in the JavaScript of TypeScript files mapped back to the TypeScript,
    /// positions within a `throw` statement to its thrown value's, and positions in a `.js`
    /// file a tool made to the author's file; positions compiled code gave, already in the
    /// source, stay.
    pub(crate) fn remap(&self, mut text: String) -> String {
        for (path, map, throws) in &self.maps {
            let tool = self.tools.get(path);
            if map.is_some() || !throws.is_empty() || tool.is_some() {
                text = remap(&text, path, map.as_ref(), throws, tool);
            }
        }
        text.replace(crate::library::KEEP, "")
    }

    /// Where the author wrote `(line, col)` (both from 1) of the file at `path` as written:
    /// the file and position its tool's source map gives, else the same.
    pub(crate) fn author(&self, path: &str, line: usize, col: usize) -> (String, usize, usize) {
        let mapped = (self.tools.get(path)).and_then(|t| author(t, line as u32, col as u32));
        match mapped {
            Some((file, line, col)) => (file, line as usize, col as usize),
            None => (path.to_string(), line, col),
        }
    }
}
