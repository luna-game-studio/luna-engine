//! The context template: a context with a prelude evaluated, kept in memory, which later
//! contexts start as copies of. Building a realm's intrinsics and evaluating a prelude cost
//! most of a fresh context; a copy costs a walk over the cells it has. A template is never
//! written anywhere and is read only by the process that built it.

use std::collections::HashSet;

use crate::atom::Atom;
use crate::embed::{Context, Error};
use crate::heap::{Heap, Ref, Value};
use crate::limits::Limits;
use crate::object::{Class, JsObject};
use crate::realm::Realm;
use crate::runtime::Runtime;

/// A context with its prelude evaluated: what [`Runtime::set_template`] makes a runtime's
/// first context a copy of. Shared between threads, which copy it at once.
pub struct Template {
    /// The runtime the prelude ran in, never run again.
    image: Runtime,
    /// Its context's realm.
    realm: Ref<Realm>,
}

impl Template {
    /// Runs `prelude` in a new context of a runtime within `limits` and keeps what it made.
    /// The prelude defines globals, evaluates scripts and modules, and binds native functions
    /// with [`Context::function`], which read the host data of whichever copy they run in.
    ///
    /// Refused, with why: a prelude that fails or leaves jobs queued, and one whose context
    /// holds what a copy cannot keep: a buffer the host lends or shares, a native function
    /// with data of its own that is no value of the heap, a `WeakRef`, a
    /// `FinalizationRegistry` or a `WeakMap` or `WeakSet` with entries, a pending promise
    /// with reactions, an iterator or generator in the middle of its run,
    /// or an object of Intl.
    pub fn build(
        limits: Limits,
        prelude: impl FnOnce(&mut Context<'_>) -> Result<(), Error>,
    ) -> Result<Template, String> {
        let mut image = Runtime::with_limits(limits);
        let realm = {
            let mut cx = image.context();
            prelude(&mut cx).map_err(|e| format!("the template's prelude failed: {e}"))?;
            cx.realm()
        };
        if image.has_jobs() {
            return Err("the template's prelude left jobs queued".into());
        }
        if !image.kept.is_empty() {
            return Err("a template cannot hold what a WeakRef keeps".into());
        }
        image.collect();
        let mut roots = vec![realm.clone().into()];
        roots.extend(image.held.iter().cloned());
        check(&mut image, roots)?;
        let template = Template { image, realm };
        // A first copy, on this thread, makes the strings it reaches shared by every copy.
        template.copy_with(&mut Runtime::new(), true);
        Ok(template)
    }

    /// Makes `rt`, a runtime without a realm, a copy of the template's: its realm, which it
    /// returns, with everything it reaches, and the names and shapes of the runtime. The
    /// strings are the template's own, shared.
    pub(crate) fn copy_into(&self, rt: &mut Runtime) -> Ref<Realm> {
        self.copy_with(rt, false)
    }

    /// Copies the template into `rt`; with `share`, the first copy, which makes the strings
    /// shared.
    fn copy_with(&self, rt: &mut Runtime, share: bool) -> Ref<Realm> {
        let image = &self.image;
        let mut copier = match share {
            true => rt.heap.sharing_copier(),
            false => rt.heap.copier(),
        };
        let atoms = image.atoms.copy(&mut copier);
        let shapes = image.shapes.copy(&mut copier);
        let realm = copier.cell(&self.realm);
        let (symbols, keys) = &image.symbol_registry;
        let symbols = symbols
            .iter()
            .map(|(key, symbol)| (key.copy(&mut copier), symbol.copy(&mut copier)))
            .collect();
        let keys = keys
            .iter()
            .map(|(atom, key)| (*atom, key.copy(&mut copier)))
            .collect();
        let words = (image.words.iter())
            .map(|(text, name)| (*text, name.copy(&mut copier)))
            .collect();
        let held = image.held.iter().map(|value| copier.value(value)).collect();
        copier.finish();
        rt.atoms = atoms;
        rt.shapes = shapes;
        rt.shapes.index(&mut rt.heap);
        rt.symbol_registry = (symbols, keys);
        rt.words = words;
        rt.held = held;
        rt.modules = image.modules.copy();
        realm
    }
}

/// Finds what a copy cannot keep of what `roots` (the context's realm and the values kept)
/// reach. The runtime's names are strings and symbols, which every copy keeps.
fn check(rt: &mut Runtime, mut todo: Vec<Value>) -> Result<(), String> {
    let mut seen = HashSet::new();
    while let Some(value) = todo.pop() {
        if !seen.insert(value.bits()) {
            continue;
        }
        if !Heap::copies(&value) {
            let what = Heap::type_name(&value).unwrap_or("a cell");
            return Err(format!("a template cannot hold a cell of `{what}`"));
        }
        if let Some(object) = value.to_ref::<JsObject>() {
            let class = rt.heap.get(&object).class();
            if let Some(what) = class.refusal() {
                return Err(format!("a template cannot hold {what}"));
            }
            if let Class::Function(function) = class
                && let Some(data) = function.native_data()
                && !Heap::copies(data)
            {
                let name = rt.get_v(&value, Atom::NAME).ok();
                let name = name.as_ref().and_then(crate::string::JsString::from_value);
                let name = name
                    .map(|name| crate::testing::text(&name))
                    .unwrap_or_default();
                return Err(format!(
                    "a template cannot hold the native function `{name}`, whose data is no \
                     value a copy keeps: give its context host data instead"
                ));
            }
        }
        todo.extend(Heap::children(&value));
    }
    Ok(())
}
