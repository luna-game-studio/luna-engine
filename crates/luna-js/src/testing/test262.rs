//! The test262 runner: reads each test's front matter, runs it with its harness files in
//! every mode it asks for, and counts the outcomes per directory.
//!
//! In scope are the tests of `test/built-ins`, `test/language`, `test/annexB` and
//! `test/intl402` whose every feature tag `features.toml` calls "in", and that no path of
//! its `paths` table keeps out. A test in scope passes, fails, or is a
//! known failure: one `known_failures.toml` lists with its reason. A listed test that
//! passes fails the run, so the list only shrinks.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use super::agent::Watchdog;
use super::{Host, text};
use crate::atom::Atom;
use crate::embed::Template;
use crate::front::Goal;
use crate::heap::Value;
use crate::object::{JsObject, Object};
use crate::runtime::Exception;
use crate::string::JsString;

/// The script that fetches test262 and official QuickJS at the pinned commits.
pub(crate) const FETCH: &str = "tools/fetch-js-sources.sh";
/// The directories of `test/` that are in scope.
const DIRECTORIES: [&str; 4] = ["annexB", "built-ins", "intl402", "language"];
/// The fuel a test may use: one that loops for ever fails instead.
pub(crate) const FUEL: u64 = 50_000_000;
/// The stack of a thread that runs tests.
pub(crate) const STACK: usize = 256 << 20;
/// How long a test that starts agents or waits may run before it is stopped.
pub(crate) const TIME_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

/// Where test262 is: `test262` in the directory `LUNA_JS_SOURCES` names, or in
/// `~/.cache/luna`. Fails, naming the script that fetches it, when it is not there.
pub fn sources() -> Result<PathBuf, String> {
    sources_in(std::env::var_os("LUNA_JS_SOURCES").map(PathBuf::from))
}

/// The directory the fetch script fetches into: `named`, what `LUNA_JS_SOURCES` is set to,
/// or `~/.cache/luna`.
pub(crate) fn cache(named: Option<PathBuf>) -> Result<PathBuf, String> {
    match named {
        Some(root) => Ok(root),
        None => {
            let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
            Ok(PathBuf::from(home).join(".cache/luna"))
        }
    }
}

/// [`sources`], with what `LUNA_JS_SOURCES` is set to.
pub fn sources_in(named: Option<PathBuf>) -> Result<PathBuf, String> {
    let test262 = cache(named)?.join("test262");
    match test262.join("test").is_dir() && test262.join("harness").is_dir() {
        true => Ok(test262),
        false => Err(format!(
            "test262 is not at {}: run {FETCH}",
            test262.display()
        )),
    }
}

/// The commit a checkout of git is at, when `checkout` is one.
fn head(checkout: &Path) -> Option<String> {
    let git = checkout.join(".git");
    let head = fs::read_to_string(git.join("HEAD")).ok()?;
    let Some(reference) = head.trim().strip_prefix("ref: ") else {
        return Some(head.trim().to_string());
    };
    // A branch: a file of its own, or a line of the packed references.
    if let Ok(commit) = fs::read_to_string(git.join(reference)) {
        return Some(commit.trim().to_string());
    }
    let packed = fs::read_to_string(git.join("packed-refs")).ok()?;
    let commit = |line: &str| {
        Some(
            line.strip_suffix(reference)?
                .split_whitespace()
                .next()?
                .to_string(),
        )
    };
    packed.lines().find_map(commit)
}

/// Fails unless the checkout `test262` is at the commit `[test262]` of `pins`, the text
/// of `sources.toml`, names: counts taken at another commit are not this pin's.
pub fn at_pin(test262: &Path, pins: &str) -> Result<(), String> {
    let pins = tables(pins)?;
    let pinned = pins.get("test262").and_then(|pin| pin.get("commit"));
    let pinned = pinned.ok_or("sources.toml pins no commit of test262")?;
    let at = test262.display();
    match head(test262) {
        Some(found) if found == *pinned => Ok(()),
        Some(found) => Err(format!(
            "test262 at {at} is at the commit {found}, not at the pinned {pinned}: run {FETCH}"
        )),
        None => Err(format!(
            "test262 at {at} is not a checkout at the pinned commit {pinned}: run {FETCH}"
        )),
    }
}

/// How a test ended: `None` when it is out of scope, else whether it passed or why not.
type Ended = Option<Result<(), String>>;

/// The tables of a file of `[section]` headers and `"key" = "value"` lines: what
/// `features.toml` and `known_failures.toml` are written in.
pub(crate) fn tables(toml: &str) -> Result<HashMap<String, BTreeMap<String, String>>, String> {
    let mut tables: HashMap<String, BTreeMap<String, String>> = HashMap::new();
    let mut section = String::new();
    for (number, line) in toml.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            section = name.to_string();
            tables.entry(section.clone()).or_default();
            continue;
        }
        let quoted = |part: &str| {
            let part = part.trim();
            part.strip_prefix('"')?
                .strip_suffix('"')
                .map(str::to_string)
        };
        // A key is quoted, or a bare word.
        let bare = |key: &str| {
            let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
            (!key.is_empty() && key.chars().all(word)).then(|| key.to_string())
        };
        let pair = line.split_once(" = ").and_then(|(key, value)| {
            Some((quoted(key).or_else(|| bare(key.trim()))?, quoted(value)?))
        });
        let (key, value) =
            pair.ok_or_else(|| format!("line {}: expected \"key\" = \"value\"", number + 1))?;
        tables
            .entry(section.clone())
            .or_default()
            .insert(key, value);
    }
    Ok(tables)
}

/// What a test's front matter says.
#[derive(Default, Debug)]
pub struct Metadata {
    /// The harness files to run before the test, besides the two every test gets.
    pub includes: Vec<String>,
    pub flags: Vec<String>,
    pub features: Vec<String>,
    /// The phase and the error's constructor, when the test is to fail.
    pub negative: Option<(String, String)>,
}

/// Reads the YAML between `/*---` and `---*/`, as far as test262 uses YAML: lists in
/// brackets or as `- item` lines, and the two keys of `negative`.
pub fn metadata(source: &str) -> Metadata {
    let mut metadata = Metadata::default();
    let Some(yaml) = source
        .split_once("/*---")
        .and_then(|(_, rest)| rest.split_once("---*/"))
    else {
        return metadata;
    };
    let mut key = "";
    for line in yaml.0.split(['\n', '\r']) {
        let (indented, line) = (line.starts_with([' ', '\t']), line.trim());
        if let (true, Some(item)) = (indented, line.strip_prefix("- ")) {
            let list = match key {
                "includes" => &mut metadata.includes,
                "flags" => &mut metadata.flags,
                "features" => &mut metadata.features,
                _ => continue,
            };
            list.push(item.trim().to_string());
            continue;
        }
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if indented {
            if key == "negative" {
                let negative = metadata.negative.get_or_insert_default();
                match name {
                    "phase" => negative.0 = value.to_string(),
                    "type" => negative.1 = value.to_string(),
                    _ => {}
                }
            }
            continue;
        }
        key = name;
        let items = value
            .trim_start_matches('[')
            .trim_end_matches(']')
            .split(',');
        let items = items
            .map(|item| item.trim().to_string())
            .filter(|item| !item.is_empty());
        match name {
            "includes" => metadata.includes.extend(items),
            "flags" => metadata.flags.extend(items),
            "features" => metadata.features.extend(items),
            _ => {}
        }
    }
    metadata
}

/// How a test in scope ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Passed,
    Failed,
    /// Failed, and `known_failures.toml` lists it.
    Known,
}

/// The counts of a directory.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Counts {
    pub passed: u32,
    pub failed: u32,
    pub known: u32,
    /// Out of scope: a feature tag or a path `features.toml` keeps out.
    pub skipped: u32,
}

impl Counts {
    /// How many tests are in scope.
    pub fn scope(&self) -> u32 {
        self.passed + self.failed + self.known
    }

    fn add(&mut self, other: Counts) {
        self.passed += other.passed;
        self.failed += other.failed;
        self.known += other.known;
        self.skipped += other.skipped;
    }
}

/// What a run found.
#[derive(Default, Debug)]
pub struct Report {
    /// The counts of each directory two levels below `test/`.
    pub directories: BTreeMap<String, Counts>,
    /// Each test in scope that failed and is not a known failure, with why.
    pub failures: Vec<(String, String)>,
    /// Each known failure, with why it fails.
    pub known: Vec<(String, String)>,
}

impl Report {
    /// The counts of every directory whose name starts with `prefix`.
    pub fn counts(&self, prefix: &str) -> Counts {
        let mut total = Counts::default();
        let within = self
            .directories
            .iter()
            .filter(|(directory, _)| directory.starts_with(prefix));
        within.for_each(|(_, counts)| total.add(*counts));
        total
    }

    /// The report as JSON: the totals, then each directory.
    pub fn json(&self) -> String {
        let row = |counts: Counts| {
            let Counts {
                passed,
                failed,
                known,
                skipped,
            } = counts;
            format!(
                "{{\"passed\": {passed}, \"failed\": {failed}, \"known\": {known}, \"skipped\": {skipped}}}"
            )
        };
        let mut json = format!(
            "{{\n  \"total\": {},\n  \"directories\": {{\n",
            row(self.counts(""))
        );
        let rows: Vec<String> = self
            .directories
            .iter()
            .map(|(name, counts)| format!("    \"{name}\": {}", row(*counts)))
            .collect();
        let _ = write!(json, "{}\n  }}\n}}\n", rows.join(",\n"));
        json
    }
}

/// A run of tests.
pub struct Run {
    /// The checkout of test262.
    pub test262: PathBuf,
    /// `features.toml`'s text.
    pub features: String,
    /// `known_failures.toml`'s text.
    pub known_failures: String,
    /// The tests to run, as paths from the checkout (`test/language/…`); every test of
    /// the directories in scope when `None`.
    pub only: Option<Vec<String>>,
}

impl Run {
    /// A run over the checkout [`sources`] finds, which has to be at the commit this crate
    /// pins, with the two files of this crate.
    pub fn at_the_pin() -> Result<Run, String> {
        let crate_files = Path::new(env!("CARGO_MANIFEST_DIR"));
        let read = |name: &str| {
            fs::read_to_string(crate_files.join(name)).map_err(|error| format!("{name}: {error}"))
        };
        let test262 = sources()?;
        at_pin(&test262, &read("sources.toml")?)?;
        let read = |name: &str| read(&format!("test262/{name}"));
        Ok(Run {
            test262,
            features: read("features.toml")?,
            known_failures: read("known_failures.toml")?,
            only: None,
        })
    }

    /// Every test file of the directories in scope, sorted.
    pub fn list(&self) -> Result<Vec<String>, String> {
        let mut tests = Vec::new();
        let mut pending: Vec<PathBuf> = DIRECTORIES
            .iter()
            .map(|directory| self.test262.join("test").join(directory))
            .collect();
        while let Some(directory) = pending.pop() {
            let entries = fs::read_dir(&directory)
                .map_err(|error| format!("{}: {error}", directory.display()))?;
            for entry in entries {
                let path = entry.map_err(|error| error.to_string())?.path();
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                if path.is_dir() {
                    pending.push(path);
                } else if name.ends_with(".js") && !name.contains("_FIXTURE") {
                    let relative = path
                        .strip_prefix(&self.test262)
                        .expect("under the checkout");
                    tests.push(relative.to_string_lossy().replace('\\', "/"));
                }
            }
        }
        tests.sort();
        Ok(tests)
    }

    /// Why `path` with these features is out of scope, when it is. Fails on a feature tag
    /// `features.toml` does not name.
    fn out_of_scope(
        tables: &HashMap<String, BTreeMap<String, String>>,
        path: &str,
        features: &[String],
    ) -> Result<bool, String> {
        let empty = BTreeMap::new();
        let known = tables.get("features").unwrap_or(&empty);
        let mut out = tables
            .get("paths")
            .unwrap_or(&empty)
            .keys()
            .any(|prefix| path.starts_with(prefix.as_str()));
        for feature in features {
            match known.get(feature) {
                Some(status) => out |= status != "in",
                None => {
                    return Err(format!(
                        "features.toml does not classify the feature '{feature}' ({path})"
                    ));
                }
            }
        }
        Ok(out)
    }

    /// The tests of the run that are in scope, sorted.
    pub fn scope(&self) -> Result<Vec<String>, String> {
        let tables = tables(&self.features)?;
        let mut scope = Vec::new();
        for path in self.list()? {
            let source = fs::read_to_string(self.test262.join(&path))
                .map_err(|error| format!("{path}: {error}"))?;
            if !Run::out_of_scope(&tables, &path, &metadata(&source).features)? {
                scope.push(path);
            }
        }
        Ok(scope)
    }

    /// Runs the tests on `threads` threads. Fails when a feature tag is not classified, or
    /// when a test listed as a known failure passes.
    pub fn run(&self, threads: usize) -> Result<Report, String> {
        let features = tables(&self.features)?;
        let known = tables(&self.known_failures)?;
        let known: BTreeMap<&String, &String> = known.values().flatten().collect();
        let tests = match &self.only {
            Some(only) => only.clone(),
            None => self.list()?,
        };
        let harness = self.harness()?;
        let next = AtomicUsize::new(0);
        // For each test: whether it is in scope, and how it ended.
        let results: Mutex<Vec<(usize, Result<Ended, String>)>> = Mutex::default();
        thread::scope(|scope| {
            for _ in 0..threads.max(1) {
                let worker = || {
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(path) = tests.get(index) else { break };
                        let result = self.one(&features, &harness, path);
                        results
                            .lock()
                            .expect("no worker panics")
                            .push((index, result));
                    }
                };
                let spawned = thread::Builder::new()
                    .stack_size(STACK)
                    .spawn_scoped(scope, worker);
                spawned.expect("a thread to run tests on");
            }
        });
        let mut results = results.into_inner().expect("no worker panics");
        results.sort_by_key(|(index, _)| *index);

        let mut report = Report::default();
        let mut fixed = Vec::new();
        for (index, result) in results {
            let path = &tests[index];
            let directory: Vec<&str> = path.split('/').skip(1).take(2).collect();
            let directory = directory.join("/");
            let directory = directory.trim_end_matches(".js");
            let counts = report.directories.entry(directory.to_string()).or_default();
            match (result?, known.get(path)) {
                (None, _) => counts.skipped += 1,
                (Some(Ok(())), None) => counts.passed += 1,
                (Some(Ok(())), Some(_)) => fixed.push(path.clone()),
                (Some(Err(why)), Some(_)) => {
                    counts.known += 1;
                    report.known.push((path.clone(), why));
                }
                (Some(Err(why)), None) => {
                    counts.failed += 1;
                    report.failures.push((path.clone(), why));
                }
            }
        }
        match fixed.is_empty() {
            true => Ok(report),
            false => Err(format!(
                "listed as a known failure but passes: {}",
                fixed.join(", ")
            )),
        }
    }

    /// The template every test that is not raw starts from: a context with `print`, `$262`
    /// and the harness files every such test runs first, `assert.js` and `sta.js`.
    fn harness(&self) -> Result<Arc<Template>, String> {
        let read = |name: &str| {
            let file = self.test262.join("harness").join(name);
            fs::read_to_string(&file).map_err(|error| format!("{}: {error}", file.display()))
        };
        let files = [
            ("assert.js", read("assert.js")?),
            ("sta.js", read("sta.js")?),
        ];
        let built = Template::build(crate::limits::Limits::default(), |cx| {
            let print = cx.function("print", 0, super::print);
            cx.set_global("print", print);
            install_262(cx);
            for (name, text) in &files {
                cx.eval(name, text)?;
                cx.run_jobs()?;
            }
            Ok(())
        });
        built.map(Arc::new)
    }

    /// Runs one test: `None` when it is out of scope, else how it ended.
    fn one(
        &self,
        features: &HashMap<String, BTreeMap<String, String>>,
        harness: &Arc<Template>,
        path: &str,
    ) -> Result<Ended, String> {
        let source = fs::read_to_string(self.test262.join(path))
            .map_err(|error| format!("{path}: {error}"))?;
        let metadata = metadata(&source);
        if Run::out_of_scope(features, path, &metadata.features)? {
            return Ok(None);
        }
        let flag = |name: &str| metadata.flags.iter().any(|flag| flag == name);
        let modes: &[bool] = match () {
            () if flag("raw") || flag("module") || flag("noStrict") => &[false],
            () if flag("onlyStrict") => &[true],
            () => &[false, true],
        };
        for strict in modes {
            let ran = catch_unwind(AssertUnwindSafe(|| {
                self.in_mode(harness, path, &source, &metadata, *strict)
            }));
            let ran = ran.unwrap_or_else(|panic| {
                let message = panic.downcast_ref::<String>().map(String::as_str);
                let message = message.or_else(|| panic.downcast_ref::<&str>().copied());
                Err(format!(
                    "the engine panicked: {}",
                    message.unwrap_or("no message")
                ))
            });
            if let Err(why) = ran {
                let mode = if *strict { "strict" } else { "sloppy" };
                return Ok(Some(Err(format!("{mode}: {why}"))));
            }
        }
        Ok(Some(Ok(())))
    }

    /// Runs a test once, in strict or in sloppy mode, on a new runtime: a copy of the
    /// harness's context, or for a raw test a fresh one.
    fn in_mode(
        &self,
        harness: &Arc<Template>,
        path: &str,
        source: &str,
        metadata: &Metadata,
        strict: bool,
    ) -> Result<(), String> {
        let flag = |name: &str| metadata.flags.iter().any(|flag| flag == name);
        let mut host = match flag("raw") {
            true => {
                let mut host = Host::new();
                host.install_262();
                host
            }
            false => Host::from_template(harness),
        };
        host.rt.set_host(Box::new(super::SystemClock {
            root: Some(self.test262.clone()),
        }));
        host.rt.refuel(FUEL);
        host.rt.set_can_block(!flag("CanBlockIsFalse"));
        let agents = host.install_agents();
        // Agents end with the test; a wait nothing notifies ends at the time limit.
        let _watchdog = source
            .contains("Atomics")
            .then(|| Watchdog::start(host.rt.terminator(), agents.clone(), TIME_LIMIT));
        let ended = self.script(&mut host, path, source, metadata, strict);
        agents.close();
        ended
    }

    /// Runs a test's script in `host`, made for it.
    fn script(
        &self,
        host: &mut Host,
        path: &str,
        source: &str,
        metadata: &Metadata,
        strict: bool,
    ) -> Result<(), String> {
        let flag = |name: &str| metadata.flags.iter().any(|flag| flag == name);
        let goal = if flag("module") {
            Goal::Module
        } else {
            Goal::Script
        };
        let negative = metadata.negative.as_ref();
        let expected = |host: &mut Host, thrown: &Exception| {
            let (_, kind) = negative.expect("a negative test");
            let name = host.constructor_name(thrown);
            match name == *kind {
                true => Ok(()),
                false => Err(format!("expected a {kind}, got {}", host.describe(thrown))),
            }
        };

        let source = if strict {
            format!("\"use strict\";\n{source}")
        } else {
            source.to_string()
        };
        if let Some((phase, _)) = negative
            && phase == "parse"
        {
            // The source is not a program: it fails before any of it runs.
            return match host.rt.compile(path, &source, goal) {
                Err(thrown) => expected(host, &thrown),
                Ok(_) => Err("expected an error before the test runs".to_string()),
            };
        }
        if !flag("raw") {
            // `assert.js` and `sta.js` are in the template the host is a copy of.
            let mut includes = Vec::new();
            if flag("async") {
                includes.push("doneprintHandle.js");
            }
            includes.extend(metadata.includes.iter().map(String::as_str));
            for include in includes {
                let file = self.test262.join("harness").join(include);
                let harness = fs::read_to_string(&file)
                    .map_err(|error| format!("{}: {error}", file.display()))?;
                if let Err(thrown) = host.run(include, &harness) {
                    return Err(format!("{include}: {}", host.describe(&thrown)));
                }
            }
        }
        let ended = match goal {
            Goal::Script => host.run(path, &source),
            Goal::Module => host.run_module(path, &source),
        };
        // An async test ends once its `waitAsync` promises are settled too.
        let ended = match ended {
            Ok(value) if flag("async") => host.drain_waits().map(|()| value),
            ended => ended,
        };
        let printed = host.take_output();
        match (ended, negative) {
            (Err(thrown), Some(_)) => expected(host, &thrown),
            (Ok(_), Some(_)) => Err("expected the test to throw".to_string()),
            (Err(thrown), None) => {
                let at = thrown
                    .at
                    .as_ref()
                    .map_or(String::new(), |at| format!(" at {}:{}", at.line, at.column));
                Err(format!("{}{at}", host.describe(&thrown)))
            }
            (Ok(_), None) if flag("async") => match printed.contains("Test262:AsyncTestComplete") {
                true => Ok(()),
                false => Err(format!("the test did not complete: {}", printed.trim_end())),
            },
            (Ok(_), None) => Ok(()),
        }
    }
}

impl Host {
    /// Gives the global object `$262`, test262's host object.
    pub fn install_262(&mut self) {
        install_262(&mut self.rt);
    }
}

fn gc(call: &mut crate::object::Call<'_>, _: Value, _: &[Value]) -> crate::object::Completion {
    call.rt.clear_kept();
    call.rt.collect();
    Ok(Value::UNDEFINED)
}

/// DetachArrayBuffer with no key: an `ArrayBuffer` the host did not lend.
fn detach_array_buffer(
    call: &mut crate::object::Call<'_>,
    _: Value,
    args: &[Value],
) -> crate::object::Completion {
    let buffer = args.first().cloned().unwrap_or(Value::UNDEFINED);
    let lent = call.rt.buffer_of(&buffer).is_some_and(|buffer| {
        matches!(
            buffer.data,
            crate::builtins::array_buffer::Data::External(_)
        )
    });
    if lent || !call.rt.detach(&buffer) {
        return Err(call
            .rt
            .type_error("not an ArrayBuffer that can be detached"));
    }
    Ok(Value::NULL)
}

/// `$262.createRealm()`: a new realm with a `$262` of its own, which it gives.
fn create_realm(
    call: &mut crate::object::Call<'_>,
    _: Value,
    _: &[Value],
) -> crate::object::Completion {
    let rt = &mut *call.rt;
    let realm = rt.new_realm();
    let outer = rt.enter(&realm);
    let host = install_262(rt);
    rt.leave(outer);
    Ok(host.into())
}

/// `$262.evalScript(text)`: runs `text` as a script of the realm of this `$262`, and gives
/// its value.
fn eval_script(
    call: &mut crate::object::Call<'_>,
    _: Value,
    args: &[Value],
) -> crate::object::Completion {
    let rt = &mut *call.rt;
    let text = rt.to_string(&args.first().cloned().unwrap_or(Value::UNDEFINED))?;
    rt.eval("evalScript", &super::text(&text))
}

/// Gives the global object of the current realm `$262`, test262's host object, with
/// `global`; `gc`, which lets go what `WeakRef`s kept and runs the cycle pass;
/// `detachArrayBuffer`; `createRealm` and `evalScript`. Returns it.
fn install_262(rt: &mut crate::Runtime) -> crate::object::Object {
    let (host, global) = (rt.new_object(), rt.global());
    let functions: [(&str, u32, crate::object::NativeFn); 4] = [
        ("gc", 0, gc),
        ("detachArrayBuffer", 1, detach_array_buffer),
        ("createRealm", 0, create_realm),
        ("evalScript", 1, eval_script),
    ];
    let flags = crate::object::Flags::WRITABLE.with(crate::object::Flags::CONFIGURABLE);
    let define =
        |rt: &mut crate::Runtime, object: &crate::object::Object, key: &str, value: Value| {
            let key = rt.name(key);
            let property = crate::object::Descriptor::data(value, flags);
            rt.define_own_property(object, &key, &property)
                .expect("an ordinary object takes a property");
        };
    define(rt, &host, "global", global.clone().into());
    for (name, length, function) in functions {
        let function = rt.native_function(name, length, function, Value::UNDEFINED);
        define(rt, &host, name, function.into());
    }
    define(rt, &global, "$262", host.clone().into());
    host
}

impl Host {
    /// The name of the constructor of what was thrown: its `constructor.name`, or the
    /// `name` it inherits when it has no constructor.
    fn constructor_name(&mut self, thrown: &Exception) -> String {
        let value = &thrown.value;
        let Some(object) = value.to_ref::<JsObject>() else {
            return String::new();
        };
        let rt = &mut self.rt;
        let read = |rt: &mut crate::Runtime, of: &Value, key: Atom| {
            let object = of.to_ref::<JsObject>()?;
            rt.get(&object, key, of).ok()
        };
        let constructor = rt.get(&object, Atom::CONSTRUCTOR, value).ok();
        let named = constructor.and_then(|constructor| read(rt, &constructor, Atom::NAME));
        let name = named.or_else(|| read(rt, value, Atom::NAME));
        let name = name.and_then(|name| JsString::from_value(&name));
        name.map(|name| text(&name)).unwrap_or_default()
    }
}

/// The tests of `scope` a sample of `count` takes: evenly spaced through the sorted list.
pub fn sample(scope: &[String], count: usize) -> Vec<String> {
    let picks =
        (0..count.min(scope.len())).map(|pick| &scope[pick * scope.len() / count.min(scope.len())]);
    picks.cloned().collect()
}

/// The syntax the compiler refuses as not supported yet, as its message names it, with the
/// slice that brings it.
const LATER_SYNTAX: [(&str, &str); 7] = [
    ("this property key", "C2"),
    ("a class", "B2"),
    ("super", "B2"),
    ("a private name", "B2"),
    ("a generator", "B3"),
    ("an async function", "B4"),
    ("a regular expression", "R3"),
];

/// The global names of ECMA-262 that a slice after the fundamental objects brings, with
/// that slice.
const LATER_GLOBALS: [(&str, &str); 40] = [
    ("Array", "C4"),
    ("ArrayBuffer", "C5"),
    ("Atomics", "M3"),
    ("BigInt", "C2"),
    ("BigInt64Array", "C6"),
    ("BigUint64Array", "C6"),
    ("DataView", "C5"),
    ("Date", "C11"),
    ("FinalizationRegistry", "C12"),
    ("Float16Array", "C6"),
    ("Float32Array", "C6"),
    ("Float64Array", "C6"),
    ("Int16Array", "C6"),
    ("Int32Array", "C6"),
    ("Int8Array", "C6"),
    ("Iterator", "C9"),
    ("JSON", "C8"),
    ("Map", "C7"),
    ("Math", "C1"),
    ("Number", "C1"),
    ("Promise", "B4"),
    ("Proxy", "C10"),
    ("Reflect", "C10"),
    ("RegExp", "R3"),
    ("Set", "C7"),
    ("SharedArrayBuffer", "C5"),
    ("String", "C3"),
    ("Uint16Array", "C6"),
    ("Uint32Array", "C6"),
    ("Uint8Array", "C6"),
    ("Uint8ClampedArray", "C6"),
    ("WeakMap", "C7"),
    ("WeakRef", "C12"),
    ("WeakSet", "C7"),
    ("decodeURI", "C3"),
    ("decodeURIComponent", "C3"),
    ("encodeURI", "C3"),
    ("encodeURIComponent", "C3"),
    ("escape", "C3"),
    ("unescape", "C3"),
];

/// The functions of test262's host object that later slices bring.
const LATER_HOST: [(&str, &str); 1] = [("detachArrayBuffer", "C5")];

/// What tells a failure that waits for a later slice from one that is the engine's to fix:
/// the names the engine has now, and the names ECMA-262's built-ins have.
pub struct Later {
    /// The name of every property of every object a new realm's global object reaches.
    has: BTreeSet<String>,
    /// The name of every directory of test262's `built-ins`: each built-in function has one.
    standard: BTreeSet<String>,
}

impl Later {
    /// Reads the names of a new realm, and of the built-ins `test262` has tests for.
    pub fn new(test262: &Path) -> Result<Later, String> {
        let mut host = Host::new();
        host.install_262();
        let rt = &mut host.rt;
        let (mut has, mut seen) = (BTreeSet::new(), BTreeSet::new());
        let mut pending: Vec<Object> = vec![rt.global()];
        while let Some(object) = pending.pop() {
            if !seen.insert(Value::from(object.clone()).bits()) {
                continue;
            }
            let reached = |value: &Value| value.to_ref::<JsObject>();
            pending.extend(reached(&rt.proto(&object)));
            let keys = rt.own_property_keys(&object).map(|keys| keys.into_vec());
            for key in keys.unwrap_or_default() {
                has.insert(rt.describe(key.atom()));
                let own = rt.get_own_property(&object, key.atom());
                let fields = own.ok().flatten().map(|own| [own.value, own.get, own.set]);
                let values = fields.into_iter().flatten().flatten();
                pending.extend(values.filter_map(|value| reached(&value)));
            }
        }
        let mut standard = BTreeSet::new();
        let mut directories = vec![test262.join("test/built-ins")];
        while let Some(directory) = directories.pop() {
            let entries = fs::read_dir(&directory)
                .map_err(|error| format!("{}: {error}", directory.display()))?;
            for entry in entries {
                let path = entry.map_err(|error| error.to_string())?.path();
                if path.is_dir() {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    standard.insert(name.into_owned());
                    directories.push(path);
                }
            }
        }
        Ok(Later { has, standard })
    }

    /// What a test that failed with `why` waits for, and the slice or phase that brings
    /// it; `None` when the failure does not name something the engine still lacks.
    pub fn waits_for(&self, why: &str) -> Option<(String, &'static str)> {
        for (syntax, slice) in LATER_SYNTAX {
            let refused = [" is", " are"]
                .iter()
                .any(|verb| why.contains(&format!("{syntax}{verb} not supported yet")));
            if refused {
                return Some((syntax.to_string(), slice));
            }
        }
        // `ReferenceError: X is not defined`, for a global of ECMA-262 the realm lacks.
        if let Some((_, rest)) = why.split_once("ReferenceError: ")
            && let Some((name, _)) = rest.split_once(" is not defined")
            && !self.has.contains(name)
            && let Some((_, slice)) = LATER_GLOBALS.iter().find(|(global, _)| *global == name)
        {
            return Some((format!("the global {name}"), slice));
        }
        // `TypeError: 'x' is not a function`, for a built-in function the realm lacks.
        if let Some((_, rest)) = why.split_once("TypeError: '")
            && let Some((name, rest)) = rest.split_once("' is not a ")
            && (rest.starts_with("function") || rest.starts_with("constructor"))
            && !self.has.contains(name)
        {
            if let Some((_, slice)) = LATER_HOST.iter().find(|(host, _)| *host == name) {
                return Some((format!("the host's {name}"), slice));
            }
            if self.standard.contains(name) {
                return Some((format!("the built-in function {name}"), "C"));
            }
        }
        None
    }
}

/// The text of `known_failures.toml` with only the tests of `failing` that `known` lists,
/// each under what it waits for now: the table [`Later::waits_for`] names, or the one it
/// was under. `failing` is every test of the list's run that fails, with why.
pub fn pruned(known: &str, failing: &[(String, String)], later: &Later) -> Result<String, String> {
    let listed = tables(known)?;
    let mut kept: BTreeMap<String, BTreeMap<&String, String>> = BTreeMap::new();
    for (path, why) in failing {
        let Some((table, entries)) = listed
            .iter()
            .find(|(_, entries)| entries.contains_key(path))
        else {
            continue;
        };
        let (table, slice) = match later.waits_for(why) {
            Some((what, slice)) => (what, slice.to_string()),
            None => (table.trim_matches('"').to_string(), entries[path].clone()),
        };
        kept.entry(table).or_default().insert(path, slice);
    }
    let header: Vec<&str> = known
        .lines()
        .take_while(|line| line.starts_with('#'))
        .collect();
    let mut text = header.join("\n");
    for (table, paths) in kept {
        let _ = write!(text, "\n\n[\"{table}\"]");
        for (path, slice) in paths {
            let _ = write!(text, "\n\"{path}\" = \"{slice}\"");
        }
    }
    text.push('\n');
    Ok(text)
}
