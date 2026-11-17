//! Modules: ECMA-262's Source Text Module Records (§16.2.1.6), with the cyclic linking and
//! the evaluation with top-level `await` of §16.2.1.5, and JSON modules. The embedder gives a
//! module's text through [`Host::load_module`](crate::embed::Host::load_module); a realm
//! keeps each module it loaded by its name and its `type` attribute, and a module record
//! the module each of its requests loaded.
//!
//! A module's bindings are variable references, one for each binding of its top-level scope:
//! its compiled body and the function that makes its function declarations capture them in
//! that order. An import binding is the exporting module's own variable reference, so a
//! module reads what another exports live, and an uninitialised one throws.

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};

use crate::atom::{Atom, Key, Name};
use crate::builtins::promise::{Handler, PromiseState};
use crate::bytecode::Code;
use crate::heap::{Accounted, Copier, Kind, Ref, References, Trace, Tracer, Value};
use crate::interp::VarRef;
use crate::job::Job;
use crate::object::{Class, Completion, Descriptor, Flags, JsObject, Object, same_value};
use crate::realm::Realm;
use crate::runtime::{Exception, Runtime};
use crate::string::JsString;

/// What a slot of a module's environment starts as.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Slot {
    /// A `let`, `const`, class or `export default` expression's binding: not initialised.
    Lexical,
    /// A `var` or function declaration's binding: `undefined` until its function is made.
    Var,
    /// An import binding: the exporting module's variable reference, given at the link.
    Import,
    /// The module itself, which `import.meta` reads.
    Module,
}

/// A module request: the specifier and the import attributes, sorted by key.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Request {
    pub(crate) specifier: String,
    pub(crate) attributes: Vec<(String, String)>,
}

impl Request {
    /// The `type` attribute, the only one a load passes on.
    fn kind(&self) -> Option<String> {
        let found = self.attributes.iter().find(|(key, _)| key == "type");
        found.map(|(_, value)| value.clone())
    }
}

/// What the compiler says of a module's source: ECMA-262's import and export entries and
/// requested modules, and the slots of its environment.
pub(crate) struct ModuleInfo {
    /// The slot of each binding, in the order the module's functions capture them.
    pub(crate) slots: Vec<Slot>,
    pub(crate) requests: Vec<Request>,
    /// Each import: its request, the name it imports (`None` for the namespace), its slot.
    pub(crate) imports: Vec<(u32, Option<Name>, u32)>,
    /// Each export of a binding of the module's own: its name and slot.
    pub(crate) locals: Vec<(Name, u32)>,
    /// Each export of another module's: its name, the request, and the name it is there
    /// (`None` for `export * as name`).
    pub(crate) indirect: Vec<(Name, u32, Option<Name>)>,
    /// The requests of `export * from`.
    pub(crate) stars: Vec<u32>,
    /// Whether the module awaits at its top level.
    pub(crate) has_await: bool,
    /// The function that makes the module's function declarations, run at the link.
    pub(crate) init: Ref<Code>,
}

/// ECMA-262's [[Status]] of a Cyclic Module Record.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Status {
    New,
    Unlinked,
    Linking,
    Linked,
    Evaluating,
    EvaluatingAsync,
    Evaluated,
}

/// What a name a module exports resolves to.
#[derive(Clone)]
enum Resolution {
    /// The binding in this slot of this module.
    Binding(Value, u32),
    /// The namespace object of this module.
    Namespace(Value),
    Ambiguous,
    None,
}

/// A module record.
pub struct Module {
    /// What the embedder resolved it to.
    pub(crate) name: String,
    /// The compiled body of a module of JavaScript; `None` for a JSON module.
    body: Option<Ref<Code>>,
    info: Option<Box<ModuleInfo>>,
    /// The slot of each export of a binding of its own, by name.
    locals: HashMap<Atom, u32>,
    /// Where in its information's indirect exports each is, by name.
    indirect: HashMap<Atom, usize>,
    /// The module of each request, once loaded.
    loaded: Vec<Value>,
    /// The variable reference of each slot.
    env: Vec<Value>,
    /// The function of its body, made at the link.
    function: Value,
    realm: Value,
    status: Status,
    dfs_index: u32,
    dfs_ancestor: u32,
    cycle_root: Value,
    async_evaluation: bool,
    async_order: u64,
    pending: u32,
    async_parents: Vec<Value>,
    error: Option<Value>,
    /// The promise of its evaluation, once asked for.
    capability: Value,
    namespace: Value,
    meta: Value,
}

impl Accounted for Module {
    const SIZE: u64 = 328;

    fn extra(&self) -> u64 {
        let lists = self.loaded.len() + self.env.len() + self.async_parents.len();
        let indexes = self.locals.len() + self.indirect.len();
        8 * lists as u64 + 24 * indexes as u64 + self.name.len() as u64
    }
}

impl Trace for Module {
    type Holds = References;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, tracer: &mut Tracer<'_>) {
        let values = self
            .loaded
            .iter()
            .chain(&self.env)
            .chain(&self.async_parents);
        values.for_each(|value| tracer.value(value));
        let own = [
            &self.function,
            &self.realm,
            &self.cycle_root,
            &self.capability,
            &self.namespace,
            &self.meta,
        ];
        own.into_iter().for_each(|value| tracer.value(value));
        if let Some(error) = &self.error {
            tracer.value(error);
        }
    }

    const COPIES: bool = true;

    fn copy(&self, copier: &mut Copier<'_>) -> Module {
        let values = |values: &[Value], copier: &mut Copier<'_>| -> Vec<Value> {
            values.iter().map(|value| copier.value(value)).collect()
        };
        let info = self.info.as_ref().map(|info| {
            let name = |name: &Option<Name>, copier: &mut Copier<'_>| {
                name.as_ref().map(|name| name.copy(copier))
            };
            Box::new(ModuleInfo {
                slots: info.slots.clone(),
                requests: info.requests.clone(),
                imports: (info.imports.iter())
                    .map(|(request, imported, slot)| (*request, name(imported, copier), *slot))
                    .collect(),
                locals: (info.locals.iter())
                    .map(|(local, slot)| (local.copy(copier), *slot))
                    .collect(),
                indirect: (info.indirect.iter())
                    .map(|(export, request, imported)| {
                        (export.copy(copier), *request, name(imported, copier))
                    })
                    .collect(),
                stars: info.stars.clone(),
                has_await: info.has_await,
                init: copier.cell(&info.init),
            })
        });
        Module {
            name: self.name.clone(),
            body: self.body.as_ref().map(|body| copier.cell(body)),
            info,
            locals: self.locals.clone(),
            indirect: self.indirect.clone(),
            loaded: values(&self.loaded, copier),
            env: values(&self.env, copier),
            function: copier.value(&self.function),
            realm: copier.value(&self.realm),
            status: self.status,
            dfs_index: self.dfs_index,
            dfs_ancestor: self.dfs_ancestor,
            cycle_root: copier.value(&self.cycle_root),
            async_evaluation: self.async_evaluation,
            async_order: self.async_order,
            pending: self.pending,
            async_parents: values(&self.async_parents, copier),
            error: self.error.as_ref().map(|error| copier.value(error)),
            capability: copier.value(&self.capability),
            namespace: copier.value(&self.namespace),
            meta: copier.value(&self.meta),
        }
    }
}

/// A namespace object's exports: their names, sorted, and what each resolves to, found
/// when the namespace is made.
pub struct Namespace {
    pub(crate) names: Vec<Name>,
    exports: HashMap<Atom, Export>,
}

/// What an export of a namespace is.
enum Export {
    /// The binding in this variable reference.
    Binding(Value),
    /// The namespace object of this module.
    Namespace(Value),
}

impl Namespace {
    pub(crate) fn trace(&self, tracer: &mut Tracer<'_>) {
        for export in self.exports.values() {
            match export {
                Export::Binding(value) | Export::Namespace(value) => tracer.value(value),
            }
        }
    }

    /// The bytes it is counted as.
    pub(crate) fn size(&self) -> u64 {
        32 + 8 * self.names.len() as u64 + 32 * self.exports.len() as u64
    }

    /// Its copy for the heap `copier` copies into.
    pub(crate) fn copy(&self, copier: &mut Copier<'_>) -> Namespace {
        let exports = (self.exports.iter())
            .map(|(atom, export)| {
                let copy = match export {
                    Export::Binding(value) => Export::Binding(copier.value(value)),
                    Export::Namespace(value) => Export::Namespace(copier.value(value)),
                };
                (*atom, copy)
            })
            .collect();
        Namespace {
            names: self.names.iter().map(|name| name.copy(copier)).collect(),
            exports,
        }
    }
}

/// What a runtime keeps of modules besides its realms' tables.
#[derive(Default)]
pub(crate) struct Modules {
    /// The last [[AsyncEvaluationOrder]] given.
    async_count: u64,
}

impl Modules {
    /// Its copy for a runtime that copies this one's modules.
    pub(crate) fn copy(&self) -> Modules {
        Modules {
            async_count: self.async_count,
        }
    }
}

/// What a message shows of a name or specifier a script chose: its first 64 characters.
fn shown(text: &str) -> String {
    const SHOWN: usize = 64;
    match text.char_indices().nth(SHOWN) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text.to_string(),
    }
}

impl Runtime {
    fn module<'a>(&'a self, value: &'a Value) -> &'a Module {
        self.heap.payload::<Module>(value).expect("a module record")
    }

    fn module_mut<'a>(&'a mut self, value: &'a Value) -> &'a mut Module {
        self.heap
            .payload_mut::<Module>(value)
            .expect("a module record")
    }

    /// The namespace object of the module called `name` that ran in the current realm.
    pub fn namespace_of(&mut self, name: &str) -> Option<Value> {
        let realm = self.realm();
        let key = (name.to_string(), None);
        let module = self.heap.get(&realm).modules.get(&key)?.clone();
        let namespace = self.module_namespace(&module);
        self.settle(namespace).ok()
    }

    /// Runs `text`, the module called `name`, in the current realm: loads the modules it
    /// imports through the host, links them and evaluates it. Gives the promise of its
    /// evaluation, which the jobs settle. A module of that name loaded in the realm before
    /// is a `TypeError`.
    pub fn run_module(&mut self, name: &str, text: &str) -> Completion {
        let completion = self.load_and_evaluate(name, text);
        self.settle(completion)
    }

    fn load_and_evaluate(&mut self, name: &str, text: &str) -> Completion {
        let realm = self.realm();
        let key = (name.to_string(), None);
        if self.heap.get(&realm).modules.contains_key(&key) {
            let message = format!("the module '{}' is loaded already", shown(name));
            return Err(self.type_error(&message));
        }
        let module = self.source_module(&realm, name, text)?;
        self.keep_module(&realm, key, &module);
        self.load_requested(&module)?;
        self.link_module(&module)?;
        self.evaluate_module(&module)
    }

    /// Keeps `module` in `realm`'s table under `key`.
    fn keep_module(&mut self, realm: &Ref<Realm>, key: (String, Option<String>), module: &Value) {
        let record = self.heap.get_mut(realm);
        record.module_names += key.0.len() as u64;
        record.modules.insert(key, module.clone());
        self.heap.reaccount(realm);
    }

    /// A module record of the JavaScript `text`, of `realm`.
    fn source_module(&mut self, realm: &Ref<Realm>, name: &str, text: &str) -> Completion {
        let (body, info) = self.compile_module(name, text)?;
        let env = info
            .slots
            .iter()
            .map(|slot| {
                let held = match slot {
                    Slot::Lexical => Value::UNINITIALIZED,
                    _ => Value::UNDEFINED,
                };
                Value::from(self.heap.alloc(VarRef(held)))
            })
            .collect();
        let locals = info
            .locals
            .iter()
            .map(|(name, slot)| (name.atom(), *slot))
            .collect();
        let indirect = info
            .indirect
            .iter()
            .enumerate()
            .map(|(at, (name, ..))| (name.atom(), at))
            .collect();
        let module = self.new_module(realm, name, Some(body), Some(Box::new(info)), env);
        let record = self.module_mut(&module);
        (record.locals, record.indirect) = (locals, indirect);
        self.heap
            .reaccount::<Module>(&module.to_ref().expect("a module record"));
        Ok(module)
    }

    /// A JSON module of `text`, of `realm`: its one export, `default`, is the parsed value.
    fn json_module(&mut self, realm: &Ref<Realm>, name: &str, text: &str) -> Completion {
        let string = JsString::from_str(&mut self.heap, text);
        let outer = self.enter(realm);
        let value = crate::builtins::json::parse_text(self, &string);
        self.leave(outer);
        let cell = Value::from(self.heap.alloc(VarRef(value?)));
        Ok(self.new_module(realm, name, None, None, vec![cell]))
    }

    fn new_module(
        &mut self,
        realm: &Ref<Realm>,
        name: &str,
        body: Option<Ref<Code>>,
        info: Option<Box<ModuleInfo>>,
        env: Vec<Value>,
    ) -> Value {
        let status = match info {
            Some(_) => Status::New,
            None => Status::Evaluated,
        };
        let module = Module {
            name: name.to_string(),
            body,
            info,
            locals: HashMap::new(),
            indirect: HashMap::new(),
            loaded: Vec::new(),
            env,
            function: Value::UNDEFINED,
            realm: realm.clone().into(),
            status,
            dfs_index: 0,
            dfs_ancestor: 0,
            cycle_root: Value::UNDEFINED,
            async_evaluation: false,
            async_order: 0,
            pending: 0,
            async_parents: Vec::new(),
            error: None,
            capability: Value::UNDEFINED,
            namespace: Value::UNDEFINED,
            meta: Value::UNDEFINED,
        };
        self.heap.alloc(module).into()
    }

    // Loading.

    /// The module `request` of the module or script called `referrer` names in `realm`:
    /// the one of the name the host resolves it to that the realm loaded before, or a new
    /// one of the text the host gives.
    fn load_request(
        &mut self,
        realm: &Ref<Realm>,
        referrer: &str,
        request: &Request,
    ) -> Completion {
        if let Some((key, _)) = request.attributes.iter().find(|(key, _)| key != "type") {
            let message = format!("the import attribute '{}' is not supported", shown(key));
            return Err(self.syntax_error(&message));
        }
        let kind = request.kind();
        if let Some(kind) = kind.as_deref().filter(|kind| *kind != "json") {
            let message = format!("the module type '{}' is not supported", shown(kind));
            return Err(self.type_error(&message));
        }
        self.charge(1)?;
        let attributes: Vec<(String, String)> = kind
            .iter()
            .map(|kind| ("type".to_string(), kind.clone()))
            .collect();
        let loaded = self
            .host
            .load_module(referrer, &request.specifier, &attributes);
        let source = match loaded {
            Ok(source) => source,
            Err(message) => return Err(self.type_error(&message)),
        };
        let key = (source.name.clone(), kind.clone());
        if let Some(module) = self.heap.get(realm).modules.get(&key) {
            return Ok(module.clone());
        }
        let module = match kind {
            Some(_) => self.json_module(realm, &source.name, &source.text)?,
            None => self.source_module(realm, &source.name, &source.text)?,
        };
        self.keep_module(realm, key, &module);
        Ok(module)
    }

    /// ECMA-262's LoadRequestedModules, with a host that loads at once: every module the
    /// graph from `root` requests, depth first in the order of the requests, a unit for
    /// each request and each module it walks.
    /// Only a module that is new is walked into. The modules walked are unlinked once the
    /// whole graph is loaded: when a load fails they stay new, and the next import that
    /// reaches any of them walks the graph again.
    fn load_requested(&mut self, root: &Value) -> Result<(), Exception> {
        if self.module(root).status != Status::New {
            return Ok(());
        }
        let mut visited = HashSet::from([root.bits()]);
        let mut stack = vec![(root.clone(), 0)];
        let mut loaded = Vec::new();
        while let Some((module, at)) = stack.last().cloned() {
            self.charge(1)?;
            let record = self.module(&module);
            let Some(info) = &record.info else {
                stack.pop();
                continue;
            };
            if at == info.requests.len() {
                loaded.push(module);
                stack.pop();
                continue;
            }
            stack.last_mut().expect("a module being loaded").1 += 1;
            let required = match record.loaded.get(at) {
                Some(required) => required.clone(),
                None => {
                    let (name, request) = (record.name.clone(), info.requests[at].clone());
                    let realm = record.realm.to_ref::<Realm>().expect("a realm");
                    let required = self.load_request(&realm, &name, &request)?;
                    self.module_mut(&module).loaded.push(required.clone());
                    required
                }
            };
            if self.module(&required).status == Status::New && visited.insert(required.bits()) {
                stack.push((required, 0));
            }
        }
        for module in loaded {
            self.module_mut(&module).status = Status::Unlinked;
        }
        Ok(())
    }

    /// Runs `step` one level deeper into a graph of modules, counted as a call from native
    /// code: a graph deeper than the re-entries a runtime allows ends in a `RangeError`.
    fn deeper<T>(
        &mut self,
        step: impl FnOnce(&mut Self) -> Result<T, Exception>,
    ) -> Result<T, Exception> {
        if self.reentries == crate::limits::MAX_REENTRIES {
            return Err(self.range_error("Maximum call stack size exceeded"));
        }
        self.reentries += 1;
        let done = step(self);
        self.reentries -= 1;
        done
    }

    // Exports.

    /// ECMA-262's GetExportedNames, into `names`, which `seen` keeps the atoms of: what
    /// `module` exports, and what the modules it exports all of export but `default`.
    fn exported_names(
        &mut self,
        module: &Value,
        visited: &mut HashSet<u64>,
        names: &mut Vec<Name>,
        seen: &mut HashSet<Atom>,
        top: bool,
    ) -> Result<(), Exception> {
        if !visited.insert(module.bits()) {
            return Ok(());
        }
        let record = self.module(module);
        let own: Vec<Name> = match &record.info {
            None => vec![Name::fixed(Atom::DEFAULT)],
            Some(info) => info
                .locals
                .iter()
                .map(|(name, _)| name.clone())
                .chain(info.indirect.iter().map(|(name, ..)| name.clone()))
                .collect(),
        };
        let stars: Vec<Value> = record
            .info
            .iter()
            .flat_map(|info| &info.stars)
            .map(|request| record.loaded[*request as usize].clone())
            .collect();
        self.charge(1 + own.len() as u64)?;
        for name in own {
            if (top || name.atom() != Atom::DEFAULT) && seen.insert(name.atom()) {
                names.push(name);
            }
        }
        for star in stars {
            self.deeper(|rt| rt.exported_names(&star, visited, names, seen, false))?;
        }
        Ok(())
    }

    /// ECMA-262's ResolveExport.
    fn resolve_export(
        &mut self,
        module: &Value,
        name: &Name,
        set: &mut HashSet<(u64, Atom)>,
    ) -> Result<Resolution, Exception> {
        self.charge(1)?;
        let record = self.module(module);
        let Some(info) = &record.info else {
            return Ok(match name.atom() == Atom::DEFAULT {
                true => Resolution::Binding(module.clone(), 0),
                false => Resolution::None,
            });
        };
        if !set.insert((module.bits(), name.atom())) {
            // A circular import request.
            return Ok(Resolution::None);
        }
        if let Some(slot) = record.locals.get(&name.atom()) {
            return Ok(Resolution::Binding(module.clone(), *slot));
        }
        if let Some((_, request, imported)) = record
            .indirect
            .get(&name.atom())
            .map(|at| &info.indirect[*at])
        {
            let target = record.loaded[*request as usize].clone();
            return match imported.clone() {
                None => Ok(Resolution::Namespace(target)),
                Some(imported) => self.deeper(|rt| rt.resolve_export(&target, &imported, set)),
            };
        }
        if name.atom() == Atom::DEFAULT {
            return Ok(Resolution::None);
        }
        let stars: Vec<Value> = info
            .stars
            .iter()
            .map(|request| record.loaded[*request as usize].clone())
            .collect();
        let mut found = Resolution::None;
        for star in stars {
            let resolution = self.deeper(|rt| rt.resolve_export(&star, name, set))?;
            found = match (resolution, found) {
                (Resolution::Ambiguous, _) => return Ok(Resolution::Ambiguous),
                (Resolution::None, found) => found,
                (resolution, Resolution::None) => resolution,
                (Resolution::Binding(a, x), Resolution::Binding(b, y))
                    if a.bits() == b.bits() && x == y =>
                {
                    Resolution::Binding(a, x)
                }
                (Resolution::Namespace(a), Resolution::Namespace(b)) if a.bits() == b.bits() => {
                    Resolution::Namespace(a)
                }
                _ => return Ok(Resolution::Ambiguous),
            };
        }
        Ok(found)
    }

    /// ResolveExport, where nothing or more than one binding is a `SyntaxError`.
    fn resolve_or_throw(&mut self, module: &Value, name: &Name) -> Result<Resolution, Exception> {
        match self.resolve_export(module, name, &mut HashSet::new())? {
            Resolution::None | Resolution::Ambiguous => {
                let shown_name = self.describe(name.atom());
                let target = shown(&self.module(module).name);
                let message = format!("the module '{target}' has no single export '{shown_name}'");
                Err(self.syntax_error(&message))
            }
            resolution => Ok(resolution),
        }
    }

    /// ECMA-262's GetModuleNamespace. Each export is resolved once, as the namespace is
    /// made.
    pub(crate) fn module_namespace(&mut self, module: &Value) -> Completion {
        let made = self.module(module).namespace.clone();
        if !made.is_undefined() {
            return Ok(made);
        }
        let (mut exported, mut seen) = (Vec::new(), HashSet::new());
        self.exported_names(module, &mut HashSet::new(), &mut exported, &mut seen, true)?;
        let (mut names, mut exports) = (Vec::new(), HashMap::new());
        for name in exported {
            let export = match self.resolve_export(module, &name, &mut HashSet::new())? {
                Resolution::Binding(owner, slot) => {
                    Export::Binding(self.module(&owner).env[slot as usize].clone())
                }
                Resolution::Namespace(owner) => Export::Namespace(owner),
                Resolution::None | Resolution::Ambiguous => continue,
            };
            exports.insert(name.atom(), export);
            names.push(name);
        }
        self.sort_names(&mut names)?;
        let class = Class::ModuleNamespace(Box::new(Namespace { names, exports }));
        let object = self.alloc_object(&Value::NULL, Vec::new(), Vec::new(), class);
        let tag = self.name("Module");
        let tag = Descriptor::data(tag_value(self, &tag), Flags::NONE);
        self.ordinary_define_own_property(&object, &Name::fixed(Atom::SYMBOL_TO_STRING_TAG), &tag);
        self.heap.get_mut(&object).set_extensible(false);
        let namespace: Value = object.into();
        self.module_mut(module).namespace = namespace.clone();
        Ok(namespace)
    }

    /// Sorts the names of a namespace's exports by their code units, a unit for each name
    /// and for each 64 code units the comparisons read.
    fn sort_names(&mut self, names: &mut [Name]) -> Result<(), Exception> {
        enum Text {
            String(JsString),
            Index(Vec<u16>),
        }
        let texts: HashMap<Atom, Text> = names
            .iter()
            .map(|name| {
                let text = match self.atoms.key(name.atom()) {
                    Key::String(string) => Text::String(string.clone()),
                    Key::Index(index) => Text::Index(index.to_string().encode_utf16().collect()),
                    Key::Symbol(_) => Text::Index(Vec::new()),
                };
                (name.atom(), text)
            })
            .collect();
        let read = std::cell::Cell::new(0_u64);
        names.sort_by(|a, b| {
            let units = |name: &Name| -> Box<dyn Iterator<Item = u16> + '_> {
                match &texts[&name.atom()] {
                    Text::String(string) => Box::new(string.units()),
                    Text::Index(units) => Box::new(units.iter().copied()),
                }
            };
            let (mut a, mut b) = (units(a), units(b));
            loop {
                read.set(read.get() + 1);
                match (a.next(), b.next()) {
                    (Some(x), Some(y)) if x == y => {}
                    (x, y) => return x.cmp(&y),
                }
            }
        });
        self.charge(names.len() as u64 + read.get() / 64)
    }

    /// Whether `atom` is a string key of the namespace object `object`, which its exports
    /// decide: a symbol key is an ordinary property's.
    pub(crate) fn namespace_key(&self, object: &Object, atom: Atom) -> bool {
        matches!(self.heap.get(object).class(), Class::ModuleNamespace(_))
            && !matches!(self.atoms.key(atom), Key::Symbol(_))
    }

    /// Whether the namespace object `object` exports `atom`.
    pub(crate) fn namespace_has(&self, object: &Object, atom: Atom) -> bool {
        match self.heap.get(object).class() {
            Class::ModuleNamespace(namespace) => namespace.exports.contains_key(&atom),
            _ => false,
        }
    }

    /// The value of the export `atom` of the namespace object `object`: what its binding
    /// holds, or `None` when the namespace has no such export.
    pub(crate) fn namespace_value(
        &mut self,
        object: &Object,
        atom: Atom,
    ) -> Result<Option<Value>, Exception> {
        let Class::ModuleNamespace(namespace) = self.heap.get(object).class() else {
            return Ok(None);
        };
        match namespace.exports.get(&atom) {
            Some(Export::Binding(cell)) => {
                let cell = cell.clone();
                let held = self
                    .heap
                    .payload::<VarRef>(&cell)
                    .expect("a binding")
                    .0
                    .clone();
                if held.is_uninitialized() {
                    let message = format!(
                        "cannot access '{}' before initialization",
                        self.describe(atom)
                    );
                    return Err(self.reference_error(&message));
                }
                Ok(Some(held))
            }
            Some(Export::Namespace(target)) => {
                let target = target.clone();
                self.module_namespace(&target).map(Some)
            }
            None => Ok(None),
        }
    }

    /// `[[DefineOwnProperty]]` of a namespace object for a string key: no change but to
    /// what the export already is.
    pub(crate) fn namespace_define(
        &mut self,
        object: &Object,
        key: &Name,
        descriptor: &Descriptor,
    ) -> Result<bool, Exception> {
        let Some(current) = self.get_own_property(object, key.atom())? else {
            return Ok(false);
        };
        if descriptor.configurable == Some(true)
            || descriptor.enumerable == Some(false)
            || descriptor.is_accessor()
            || descriptor.writable == Some(false)
        {
            return Ok(false);
        }
        Ok(match &descriptor.value {
            Some(value) => same_value(value, &current.value.unwrap_or(Value::UNDEFINED)),
            None => true,
        })
    }

    // Linking.

    /// ECMA-262's Link.
    fn link_module(&mut self, module: &Value) -> Result<(), Exception> {
        let mut stack = Vec::new();
        if let Err(thrown) = self.inner_link(module, &mut stack, 0) {
            for linking in stack {
                self.module_mut(&linking).status = Status::Unlinked;
            }
            return Err(thrown);
        }
        Ok(())
    }

    /// ECMA-262's InnerModuleLinking.
    fn inner_link(
        &mut self,
        module: &Value,
        stack: &mut Vec<Value>,
        mut index: u32,
    ) -> Result<u32, Exception> {
        let record = self.module(module);
        if record.status != Status::Unlinked {
            return Ok(index);
        }
        let record = self.module_mut(module);
        record.status = Status::Linking;
        (record.dfs_index, record.dfs_ancestor) = (index, index);
        index += 1;
        stack.push(module.clone());
        let loaded = self.module(module).loaded.clone();
        for required in &loaded {
            index = self.deeper(|rt| rt.inner_link(required, stack, index))?;
            let required = self.module(required);
            if required.status == Status::Linking {
                let ancestor = required.dfs_ancestor;
                let record = self.module_mut(module);
                record.dfs_ancestor = record.dfs_ancestor.min(ancestor);
            }
        }
        self.initialize_environment(module)?;
        let record = self.module(module);
        if record.dfs_ancestor == record.dfs_index {
            while let Some(done) = stack.pop() {
                self.module_mut(&done).status = Status::Linked;
                if done.bits() == module.bits() {
                    break;
                }
            }
        }
        Ok(index)
    }

    /// ECMA-262's InitializeEnvironment: checks the indirect exports, binds the imports to
    /// the variable references they name, and makes the function declarations.
    fn initialize_environment(&mut self, module: &Value) -> Result<(), Exception> {
        let record = self.module(module);
        let info = record.info.as_ref().expect("a module of JavaScript");
        let indirect: Vec<Name> = info
            .indirect
            .iter()
            .map(|(name, ..)| name.clone())
            .collect();
        let imports = info.imports.clone();
        let (slots, init) = (info.slots.clone(), info.init.clone());
        let loaded = record.loaded.clone();
        for name in &indirect {
            self.resolve_or_throw(module, name)?;
        }
        for (request, imported, slot) in imports {
            self.charge(1)?;
            let target = loaded[request as usize].clone();
            let cell = match imported {
                None => {
                    let namespace = self.module_namespace(&target)?;
                    Value::from(self.heap.alloc(VarRef(namespace)))
                }
                Some(imported) => match self.resolve_or_throw(&target, &imported)? {
                    Resolution::Binding(owner, at) => self.module(&owner).env[at as usize].clone(),
                    Resolution::Namespace(owner) => {
                        let namespace = self.module_namespace(&owner)?;
                        Value::from(self.heap.alloc(VarRef(namespace)))
                    }
                    Resolution::None | Resolution::Ambiguous => unreachable!("thrown above"),
                },
            };
            self.module_mut(module).env[slot as usize] = cell;
        }
        // The module's own slot holds the module, for `import.meta`.
        if let Some(at) = slots.iter().position(|slot| *slot == Slot::Module) {
            let cell = self.module(module).env[at].clone();
            self.heap.payload_mut::<VarRef>(&cell).expect("a binding").0 = module.clone();
        }
        let realm = self
            .module(module)
            .realm
            .to_ref::<Realm>()
            .expect("a realm");
        let outer = self.enter(&realm);
        let made = (|| {
            let env = self.module(module).env.clone();
            self.charge(env.len() as u64)?;
            let init = self.module_closure(init, &env);
            self.run_closure(&init, Value::UNDEFINED, Value::UNDEFINED, &[], false)?;
            let body = self
                .module(module)
                .body
                .clone()
                .expect("a module of JavaScript");
            let function = self.module_closure(body, &env);
            self.module_mut(module).function = function;
            Ok(())
        })();
        self.leave(outer);
        made
    }

    /// A function of `code` that captures the variable references `env`.
    fn module_closure(&mut self, code: Ref<Code>, env: &[Value]) -> Value {
        let (this, new_target) = (Value::UNDEFINED, Value::UNDEFINED);
        self.closure_capturing(code, this, new_target, env.to_vec())
            .into()
    }

    // Evaluation.

    /// ECMA-262's Evaluate: the promise of the evaluation of `module` and what it imports.
    fn evaluate_module(&mut self, module: &Value) -> Completion {
        let mut module = module.clone();
        let record = self.module(&module);
        if matches!(record.status, Status::EvaluatingAsync | Status::Evaluated)
            && !record.cycle_root.is_undefined()
        {
            module = record.cycle_root.clone();
        }
        let made = self.module(&module).capability.clone();
        if !made.is_undefined() {
            return Ok(made);
        }
        let promise = self.new_promise();
        self.module_mut(&module).capability = promise.clone();
        let mut stack = Vec::new();
        match self.inner_evaluate(&module, &mut stack, 0) {
            Err(thrown) if thrown.terminated.is_some() => return Err(thrown),
            Err(thrown) => {
                for evaluating in stack {
                    let record = self.module_mut(&evaluating);
                    record.status = Status::Evaluated;
                    record.error = Some(thrown.value.clone());
                }
                self.reject_promise(&promise, thrown.value);
            }
            Ok(_) => {
                if !self.module(&module).async_evaluation {
                    self.resolve_promise(&promise, Value::UNDEFINED)?;
                }
            }
        }
        Ok(promise)
    }

    /// ECMA-262's InnerModuleEvaluation.
    fn inner_evaluate(
        &mut self,
        module: &Value,
        stack: &mut Vec<Value>,
        mut index: u32,
    ) -> Result<u32, Exception> {
        let record = self.module(module);
        match record.status {
            Status::EvaluatingAsync | Status::Evaluated => {
                return match &record.error {
                    None => Ok(index),
                    Some(error) => Err(Exception::new(error.clone())),
                };
            }
            Status::Evaluating => return Ok(index),
            _ => {}
        }
        self.charge(1)?;
        let record = self.module_mut(module);
        record.status = Status::Evaluating;
        (record.dfs_index, record.dfs_ancestor, record.pending) = (index, index, 0);
        index += 1;
        stack.push(module.clone());
        let loaded = self.module(module).loaded.clone();
        for required in &loaded {
            index = self.deeper(|rt| rt.inner_evaluate(required, stack, index))?;
            let mut required = required.clone();
            let record = self.module(&required);
            if record.status == Status::Evaluating {
                let ancestor = record.dfs_ancestor;
                let this = self.module_mut(module);
                this.dfs_ancestor = this.dfs_ancestor.min(ancestor);
            } else if record.info.is_some() {
                required = record.cycle_root.clone();
                if let Some(error) = &self.module(&required).error {
                    return Err(Exception::new(error.clone()));
                }
            }
            if self.module(&required).async_evaluation {
                self.module_mut(module).pending += 1;
                self.module_mut(&required)
                    .async_parents
                    .push(module.clone());
            }
        }
        let record = self.module(module);
        let has_await = record.info.as_ref().is_some_and(|info| info.has_await);
        if record.pending > 0 || has_await {
            self.modules.async_count += 1;
            let order = self.modules.async_count;
            let record = self.module_mut(module);
            (record.async_evaluation, record.async_order) = (true, order);
            if record.pending == 0 {
                self.execute_async(module)?;
            }
        } else {
            self.execute(module)?;
        }
        let record = self.module(module);
        if record.dfs_ancestor == record.dfs_index {
            while let Some(done) = stack.pop() {
                let record = self.module_mut(&done);
                record.status = match record.async_evaluation {
                    true => Status::EvaluatingAsync,
                    false => Status::Evaluated,
                };
                record.cycle_root = module.clone();
                if done.bits() == module.bits() {
                    break;
                }
            }
        }
        Ok(index)
    }

    /// Runs the body of a module that does not await at its top level.
    fn execute(&mut self, module: &Value) -> Result<(), Exception> {
        let function = self.module(module).function.clone();
        if function.is_undefined() {
            return Ok(());
        }
        self.run_closure(&function, Value::UNDEFINED, Value::UNDEFINED, &[], false)
            .map(drop)
    }

    /// ECMA-262's ExecuteAsyncModule: runs the body of a module that awaits, whose promise
    /// goes on with the modules that wait for it.
    fn execute_async(&mut self, module: &Value) -> Result<(), Exception> {
        let function = self.module(module).function.clone();
        let promise =
            self.run_closure(&function, Value::UNDEFINED, Value::UNDEFINED, &[], false)?;
        let (fulfilled, rejected) = (
            Handler::ModuleFulfilled(module.clone()),
            Handler::ModuleRejected(module.clone()),
        );
        self.perform_then(&promise, fulfilled, rejected, None);
        Ok(())
    }

    /// ECMA-262's GatherAvailableAncestors, with a list of the modules still to look at
    /// in place of the recursion.
    fn gather_ancestors(&mut self, module: &Value) -> Vec<Value> {
        let (mut list, mut listed) = (Vec::new(), HashSet::new());
        let mut waiting = vec![module.clone()];
        while let Some(module) = waiting.pop() {
            let parents = self.module(&module).async_parents.clone();
            for parent in parents {
                let root = self.module(&parent).cycle_root.clone();
                let failed = !root.is_undefined() && self.module(&root).error.is_some();
                if listed.contains(&parent.bits()) || failed {
                    continue;
                }
                let record = self.module_mut(&parent);
                record.pending -= 1;
                if record.pending == 0 {
                    let has_await = record.info.as_ref().is_some_and(|info| info.has_await);
                    listed.insert(parent.bits());
                    list.push(parent.clone());
                    if !has_await {
                        waiting.push(parent);
                    }
                }
            }
        }
        list
    }

    /// ECMA-262's AsyncModuleExecutionFulfilled.
    pub(crate) fn module_fulfilled(&mut self, module: &Value) -> Result<(), Exception> {
        if self.module(module).status == Status::Evaluated {
            return Ok(());
        }
        let record = self.module_mut(module);
        (record.async_evaluation, record.status) = (false, Status::Evaluated);
        let capability = record.capability.clone();
        if !capability.is_undefined() {
            self.resolve_promise(&capability, Value::UNDEFINED)?;
        }
        let mut list = self.gather_ancestors(module);
        self.charge(list.len() as u64)?;
        list.sort_by_key(|m| self.module(m).async_order);
        for ready in list {
            self.charge(1)?;
            let record = self.module(&ready);
            if record.status == Status::Evaluated {
                continue;
            }
            if record.info.as_ref().is_some_and(|info| info.has_await) {
                self.execute_async(&ready)?;
                continue;
            }
            match self.execute(&ready) {
                Err(thrown) if thrown.terminated.is_some() => return Err(thrown),
                Err(thrown) => self.module_rejected(&ready, thrown.value)?,
                Ok(()) => {
                    let record = self.module_mut(&ready);
                    (record.async_evaluation, record.status) = (false, Status::Evaluated);
                    let capability = record.capability.clone();
                    if !capability.is_undefined() {
                        self.resolve_promise(&capability, Value::UNDEFINED)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// ECMA-262's AsyncModuleExecutionRejected, with a list of the modules still to
    /// reject in place of the recursion.
    pub(crate) fn module_rejected(
        &mut self,
        module: &Value,
        error: Value,
    ) -> Result<(), Exception> {
        let mut rejecting = vec![module.clone()];
        while let Some(module) = rejecting.pop() {
            if self.module(&module).status == Status::Evaluated {
                continue;
            }
            let record = self.module_mut(&module);
            record.error = Some(error.clone());
            (record.status, record.async_evaluation) = (Status::Evaluated, false);
            let (parents, capability) = (record.async_parents.clone(), record.capability.clone());
            if !capability.is_undefined() {
                self.reject_promise(&capability, error.clone());
            }
            self.charge(parents.len() as u64)?;
            // The first parent is rejected first, as the recursion does.
            rejecting.extend(parents.into_iter().rev());
        }
        Ok(())
    }

    // import() and import.meta.

    /// ECMA-262's EvaluateImportCall past the evaluation of its operands: the promise of the
    /// namespace of the module `specifier` names, imported by `referrer`.
    pub(crate) fn import_call(
        &mut self,
        referrer: &str,
        specifier: &Value,
        options: &Value,
    ) -> Completion {
        let promise = self.new_promise();
        match self.import_request(specifier, options) {
            Ok(request) => match self.load_request(&self.realm(), referrer, &request) {
                Ok(module) => {
                    let loaded = self.load_requested(&module).map(|()| module);
                    let job = match loaded {
                        Ok(module) => Job::Import {
                            promise: promise.clone(),
                            module,
                        },
                        Err(thrown) if thrown.terminated.is_some() => return Err(thrown),
                        Err(thrown) => Job::ImportFailed {
                            promise: promise.clone(),
                            reason: thrown.value,
                        },
                    };
                    self.enqueue(job);
                }
                Err(thrown) if thrown.terminated.is_some() => return Err(thrown),
                Err(thrown) => self.reject_promise(&promise, thrown.value),
            },
            Err(thrown) if thrown.terminated.is_some() => return Err(thrown),
            Err(thrown) => self.reject_promise(&promise, thrown.value),
        }
        Ok(promise)
    }

    /// The request of `import(specifier, options)`: the specifier as a string and the
    /// attributes of `options.with`, sorted by key.
    fn import_request(&mut self, specifier: &Value, options: &Value) -> Result<Request, Exception> {
        let specifier = self.to_string(specifier)?;
        let specifier = crate::testing::text(&specifier);
        let mut attributes = Vec::new();
        if !options.is_undefined() {
            let Some(options) = options.to_ref::<JsObject>() else {
                return Err(self.type_error("the options of import() are not an object"));
            };
            let with = self.word("with");
            let receiver = options.clone().into();
            let with = self.get(&options, with.atom(), &receiver)?;
            if !with.is_undefined() {
                let Some(with) = with.to_ref::<JsObject>() else {
                    return Err(self.type_error("the attributes of import() are not an object"));
                };
                let receiver: Value = with.clone().into();
                for key in self.own_property_keys(&with)? {
                    self.charge(1)?;
                    if matches!(self.atoms.key(key.atom()), Key::Symbol(_)) {
                        continue;
                    }
                    let own = self.get_own_property(&with, key.atom())?;
                    if !own.is_some_and(|own| own.enumerable == Some(true)) {
                        continue;
                    }
                    let value = self.get(&with, key.atom(), &receiver)?;
                    let Some(value) = JsString::from_value(&value) else {
                        return Err(self.type_error("an import attribute's value is not a string"));
                    };
                    let key = self.describe(key.atom());
                    attributes.push((key, crate::testing::text(&value)));
                }
            }
        }
        attributes.sort();
        Ok(Request {
            specifier,
            attributes,
        })
    }

    /// The job of an `import()` whose module and those it imports are loaded: links and
    /// evaluates it, and settles `promise` with its namespace once it is evaluated.
    pub(crate) fn finish_import(
        &mut self,
        promise: &Value,
        module: &Value,
    ) -> Result<(), Exception> {
        if let Err(thrown) = self.link_module(module) {
            if thrown.terminated.is_some() {
                return Err(thrown);
            }
            self.reject_promise(promise, thrown.value);
            return Ok(());
        }
        let evaluated = self.evaluate_module(module)?;
        let capability = crate::builtins::promise::Capability {
            promise: promise.clone(),
            resolve: Value::UNDEFINED,
            reject: Value::UNDEFINED,
        };
        let fulfilled = Handler::ImportNamespace(module.clone());
        let rejected = Handler::Function(Value::UNDEFINED);
        self.perform_then(&evaluated, fulfilled, rejected, Some(capability));
        Ok(())
    }

    /// `import.meta` of the module whose own slot holds `module`: made, with what the host
    /// gives, the first time.
    pub(crate) fn import_meta(&mut self, module: &Value) -> Completion {
        let made = self.module(module).meta.clone();
        if !made.is_undefined() {
            return Ok(made);
        }
        let name = self.module(module).name.clone();
        let properties = self.host.import_meta(&name);
        let meta = self.object_with_proto(&Value::NULL);
        for (key, value) in properties {
            self.charge(1)?;
            let key = self.name(&key);
            let value = JsString::from_str(&mut self.heap, &value).into();
            self.create_data_property(&meta, &key, value)?;
        }
        let meta: Value = meta.into();
        self.module_mut(module).meta = meta.clone();
        Ok(meta)
    }

    /// The state of the promise `promise` of this runtime and its result, for an embedder
    /// that waits for a module's evaluation.
    pub fn promise_state(&self, promise: &Value) -> Option<(PromiseState, Value)> {
        let object = self.heap.payload::<JsObject>(promise)?;
        match object.class() {
            Class::Promise(data) => Some((data.state, data.result.clone())),
            _ => None,
        }
    }
}

/// The string value of a name.
fn tag_value(rt: &Runtime, name: &Name) -> Value {
    rt.key_value(name)
}
