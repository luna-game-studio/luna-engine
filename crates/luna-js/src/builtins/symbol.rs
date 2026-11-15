//! `Symbol`: the function, the registry of `Symbol.for`, and the well-known symbols.

use super::arg;
use crate::atom::{Atom, Name, Symbol};
use crate::heap::Value;
use crate::object::{Call, Class, Completion, Flags, JsObject};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};
use crate::string::JsString;

/// The well-known symbols, as `Symbol` names them, in the order official QuickJS lists
/// them.
const WELL_KNOWN: [(&str, Atom); 13] = [
    ("toPrimitive", Atom::SYMBOL_TO_PRIMITIVE),
    ("iterator", Atom::SYMBOL_ITERATOR),
    ("match", Atom::SYMBOL_MATCH),
    ("matchAll", Atom::SYMBOL_MATCH_ALL),
    ("replace", Atom::SYMBOL_REPLACE),
    ("search", Atom::SYMBOL_SEARCH),
    ("split", Atom::SYMBOL_SPLIT),
    ("toStringTag", Atom::SYMBOL_TO_STRING_TAG),
    ("isConcatSpreadable", Atom::SYMBOL_IS_CONCAT_SPREADABLE),
    ("hasInstance", Atom::SYMBOL_HAS_INSTANCE),
    ("species", Atom::SYMBOL_SPECIES),
    ("unscopables", Atom::SYMBOL_UNSCOPABLES),
    ("asyncIterator", Atom::SYMBOL_ASYNC_ITERATOR),
];

pub(super) fn install(rt: &mut Runtime) {
    let prototype = rt.new_object();
    rt.set_intrinsic(Intrinsic::SymbolPrototype, prototype.clone().into());
    let symbol = rt.native_constructor("Symbol", 0, call, construct, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::Symbol, symbol.clone().into());
    rt.methods(&symbol, &[("for", 1, symbol_for), ("keyFor", 1, key_for)]);
    for (name, atom) in WELL_KNOWN {
        let (key, value) = (rt.name(name), rt.key_value(&Name::fixed(atom)));
        rt.define(&symbol, &key, value, Flags::NONE);
    }
    rt.methods(
        &prototype,
        &[("toString", 0, to_string), ("valueOf", 0, value_of)],
    );
    rt.symbol_method(
        &prototype,
        Atom::SYMBOL_TO_PRIMITIVE,
        "[Symbol.toPrimitive]",
        value_of,
        Flags::CONFIGURABLE,
    );
    let tag = rt.string("Symbol").into();
    let key = Name::fixed(Atom::SYMBOL_TO_STRING_TAG);
    rt.define(&prototype, &key, tag, Flags::CONFIGURABLE);
    rt.getter(&prototype, "description", description);
    rt.link(&symbol, &prototype);
}

/// `Symbol(description)`: a new symbol.
fn call(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let description = arg(args, 0);
    let description = match description.is_undefined() {
        true => None,
        false => Some(rt.to_string(&description)?),
    };
    Ok(rt.symbol(description).into())
}

fn construct(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Err(call.rt.type_error("Symbol is not a constructor"))
}

fn symbol_for(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let key = rt.to_string(&arg(args, 0))?;
    if let Some(symbol) = rt.symbol_registry.0.get(&key) {
        return Ok(symbol.clone().into());
    }
    let symbol = rt.symbol(Some(key.clone()));
    rt.symbol_registry.0.insert(key.clone(), symbol.clone());
    rt.symbol_registry.1.insert(symbol.name().atom(), key);
    Ok(symbol.into())
}

fn key_for(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let Some(symbol) = Symbol::from_value(&arg(args, 0)) else {
        return Err(rt.type_error("Symbol.keyFor needs a symbol"));
    };
    let key = rt.symbol_registry.1.get(&symbol.name().atom());
    Ok(key.map_or(Value::UNDEFINED, |key| key.clone().into()))
}

/// The symbol `this` is, or wraps.
fn this_symbol(rt: &mut Runtime, this: &Value, method: &str) -> Result<Symbol, Exception> {
    let wrapped = match rt.heap.payload::<JsObject>(this).map(JsObject::class) {
        Some(Class::Symbol(value)) => Symbol::from_value(value),
        _ => Symbol::from_value(this),
    };
    wrapped.ok_or_else(|| {
        rt.type_error(&format!(
            "Symbol.prototype.{method} needs a symbol as its this"
        ))
    })
}

fn to_string(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let symbol = this_symbol(rt, &this, "toString")?;
    Ok(rt.symbol_descriptive_string(&symbol)?.into())
}

impl Runtime {
    /// ECMA-262's SymbolDescriptiveString: `Symbol(description)`.
    pub(crate) fn symbol_descriptive_string(
        &mut self,
        symbol: &Symbol,
    ) -> Result<JsString, Exception> {
        let (start, end) = (self.string("Symbol("), self.string(")"));
        let start = match symbol.description() {
            Some(description) => self.concat(&start, description)?,
            None => start,
        };
        self.concat(&start, &end)
    }
}

fn value_of(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    this_symbol(call.rt, &this, "valueOf").map(Value::from)
}

fn description(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let symbol = this_symbol(call.rt, &this, "description")?;
    let description = symbol.description().cloned();
    Ok(description.map_or(Value::UNDEFINED, Value::from))
}
