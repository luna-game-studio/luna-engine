//! Where a script module's files come from (its directory, or files handed over in memory: the
//! web build has no file system), and the program they make: every file the entry reaches,
//! transformed, with its imports checked and resolved.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use luna_js_syntax::{Budget, Unbounded};

use crate::edit::EditMap;
use crate::transform::{
    PAST_CAP, Rewrite, Room, Throw, ToolMap, author, is_typescript, line_col, remap, tool_map,
    transform_with, typescript,
};

#[derive(Clone)]
pub(crate) enum Source {
    Dir(PathBuf),
    /// Text by path relative to the module's directory.
    Files(Arc<BTreeMap<String, String>>),
}

impl Source {
    /// The file at `path`, relative to the module's directory; never one outside it.
    pub(crate) fn read(&self, path: &str) -> Result<String, String> {
        match self {
            Source::Dir(dir) => {
                let inside = luna_data::within(path);
                let inside = inside.ok_or_else(|| outside(path))?;
                let p = dir.join(inside);
                std::fs::read_to_string(&p).map_err(|e| format!("cannot read {}: {e}", p.display()))
            }
            Source::Files(files) => files
                .get(path)
                .cloned()
                .ok_or_else(|| format!("the module has no file `{path}`")),
        }
    }

    /// Charges the text of the file at `path`, by its size, to `budget`: an error when it is
    /// past what is left. A file that is not there is charged nothing; its read says why.
    fn charge(&self, path: &str, budget: &mut dyn Budget) -> Result<(), String> {
        let size = match self {
            Source::Dir(dir) => luna_data::within(path)
                .and_then(|p| std::fs::metadata(dir.join(p)).ok())
                .map(|m| m.len()),
            Source::Files(files) => files.get(path).map(|t| t.len() as u64),
        };
        let size = usize::try_from(size.unwrap_or(0)).unwrap_or(usize::MAX);
        (budget.take(size)).map_err(|_| format!("`{path}` is larger {PAST_CAP}"))
    }

    fn has(&self, path: &str) -> bool {
        match self {
            Source::Dir(dir) => luna_data::within(path).is_some_and(|p| dir.join(p).is_file()),
            Source::Files(files) => files.contains_key(path),
        }
    }

    /// The file a relative import of `name` from `base` names: the path itself, or with `.js`
    /// added. A TypeScript file found where no JavaScript is is an error that says so.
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
        let found = [path.clone(), format!("{path}.js")]
            .into_iter()
            .find(|p| self.has(p) && !is_typescript(p));
        if let Some(found) = found {
            return Ok(found);
        }
        let stem = path.strip_suffix(".js").unwrap_or(&path);
        let ts = [path.clone(), format!("{stem}.ts")]
            .into_iter()
            .find(|p| self.has(p));
        Err(match ts {
            Some(ts) => typescript(&ts),
            None => format!("the module has no file `{path}`"),
        })
    }
}

/// Why `path` is not read: it is outside the module's directory.
fn outside(path: &str) -> String {
    format!("`{path}` is outside the module's directory, which is all a module may read")
}

/// The module only contract modules import: the runtime's handle maker.
pub(crate) const CONTRACT_RUNTIME: &str = "luna:contract";

/// A script module's JavaScript: its files and the contract modules they import.
#[derive(Default)]
pub(crate) struct Program {
    /// JavaScript by module name: files by their path, contract modules by their module's name.
    code: HashMap<String, String>,
    /// Where each import leads: (importing file, specifier) to module name.
    links: HashMap<(String, String), String>,
    /// Per file, by path: its source map when its JavaScript is not the file as written, and
    /// its `throw` statements.
    maps: Vec<(String, Option<EditMap>, Vec<Throw>)>,
    /// The source maps the tools that made the module's `.js` files left for them, by path.
    tools: HashMap<String, ToolMap>,
    /// Why the first such map that could not be had is ignored, with its file.
    pub(crate) map_error: Option<String>,
    /// The source map files read, by path: a tool rewrites them as it rewrites the `.js`.
    pub(crate) maps_read: Vec<String>,
    /// The module's files as written, by path, in the order they were read.
    pub(crate) sources: Vec<(String, String)>,
    /// `Math`'s transcendental functions are `luna.math`'s: its module's manifest says
    /// `determinism = "platform"`, or the module ships compiled.
    pub(crate) platform: bool,
    /// The module ships compiled: `**` is `Math.pow`.
    compiled: bool,
    /// The bytes a parse of one of its files may take: a sandboxed module's memory cap.
    room: Option<usize>,
    /// Per file, by path: the map from its text back to the code it wraps.
    wrapped: HashMap<String, EditMap>,
}

/// The bytes of a memory cap of `memory_mb` MiB, at most what a 32-bit target addresses, so a
/// cap reads the same natively and on the web.
pub(crate) fn room(memory_mb: u32) -> usize {
    (u64::from(memory_mb) << 20).min(u32::MAX.into()) as usize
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
    /// (`eval`, `Function`) is an error with its position. A file is parsed within `room`
    /// bytes, when that is given: a sandboxed module's memory cap.
    pub(crate) fn build(
        source: &Source,
        entry: &str,
        platform: bool,
        compiled: bool,
        room: Option<usize>,
        mut contract: impl FnMut(&str) -> Result<String, String>,
    ) -> Result<Program, String> {
        let mut program = Program {
            code: HashMap::new(),
            links: HashMap::new(),
            maps: Vec::new(),
            tools: HashMap::new(),
            map_error: None,
            maps_read: Vec::new(),
            sources: Vec::new(),
            platform: platform || compiled,
            compiled: compiled && !platform,
            room,
            wrapped: HashMap::new(),
        };
        if is_typescript(entry) {
            return Err(typescript(entry));
        }
        let mut queue = vec![entry.to_string()];
        while let Some(path) = queue.pop() {
            if program.code.contains_key(&path) {
                continue;
            }
            // A file and its source map share the module's memory: each text is charged
            // before it is read.
            let mut budget = program.budget();
            source.charge(&path, &mut *budget)?;
            let text = source.read(&path)?;
            let t = transform_with(&path, &text, &[], program.compiled, &mut *program.budget())?;
            if let Some(why) = &t.from_string {
                return Err(why.clone());
            }
            if let (true, Some(url)) = (path.ends_with(".js"), &t.map_url) {
                let maps = &mut program.maps_read;
                let beside = |url: &str, budget: &mut dyn Budget| {
                    let file = source.relative(&path, url);
                    let outside = format!("`{url}` is not a file in the module's directory");
                    let file = file.map_err(|_| outside)?;
                    source.charge(&file, budget)?;
                    let text = source.read(&file)?;
                    maps.push(file.clone());
                    Ok((text, file))
                };
                match tool_map(url, beside, &mut *budget) {
                    Ok((map, file)) => {
                        let from = file.unwrap_or_else(|| path.clone());
                        program.tools.insert(path.clone(), (map, from));
                    }
                    Err(why) => {
                        program.map_error.get_or_insert(format!("{path}: {why}"));
                    }
                }
            }
            program.sources.push((path.clone(), text.clone()));
            if let (true, Some((line, col))) = (platform, t.power) {
                return Err(format!(
                    "a `platform` module computes powers with `Math.pow`, which is luna.math's \
                     there; `**` is the engine's, which rounds differently between engines\n    \
                     at {path}:{line}:{col}"
                ));
            }
            for (name, at) in t.imports.into_iter().zip(t.import_at) {
                let target = if name == "luna" {
                    name.clone()
                } else if name.starts_with("./") || name.starts_with("../") {
                    let file = source.relative(&path, &name).map_err(|why| {
                        let (line, col) = line_col(&text, at);
                        format!(
                            "{}\n    at {path}:{line}:{col}",
                            refused(&path, &name, &why)
                        )
                    });
                    let file = file?;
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
            let t = transform_with(path, text, plan, self.compiled, &mut *self.budget())?;
            self.maps.retain(|(p, ..)| p != path);
            self.maps.push((path.clone(), t.map, t.throws));
            self.code.insert(path.clone(), t.code);
            let glue = (path.clone(), CONTRACT_RUNTIME.to_string());
            self.links.insert(glue, CONTRACT_RUNTIME.into());
        }
        Ok(())
    }

    /// Maps positions in file `path` back to the code it wraps with `map`.
    pub(crate) fn wrapped(&mut self, path: &str, map: EditMap) {
        self.wrapped.insert(path.to_string(), map);
    }

    /// The budget of a parse of one of the module's files.
    fn budget(&self) -> Box<dyn Budget> {
        match self.room {
            Some(left) => Box::new(Room { left }),
            None => Box::new(Unbounded),
        }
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

    /// `text` with positions in the JavaScript luna edited mapped back to the file as written,
    /// positions within a `throw` statement to its thrown value's, and positions in a `.js`
    /// file a tool made to the author's file; positions compiled code gave, already in the
    /// source, stay.
    pub(crate) fn remap(&self, mut text: String) -> String {
        for (path, map, throws) in &self.maps {
            let tool = self.tools.get(path);
            let wrapped = self.wrapped.get(path);
            if map.is_some() || !throws.is_empty() || tool.is_some() || wrapped.is_some() {
                text = remap(&text, path, map.as_ref(), throws, wrapped, tool);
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

#[cfg(test)]
mod tests {
    use super::room;

    #[test]
    fn a_memory_cap_is_the_same_number_of_bytes_on_every_target() {
        assert_eq!(room(1), 1 << 20);
        assert_eq!(room(4095), 4095 << 20);
        // No more than a 32-bit target addresses, there and natively alike.
        assert_eq!(room(4096), u32::MAX as usize);
        assert_eq!(room(u32::MAX), u32::MAX as usize);
    }
}
