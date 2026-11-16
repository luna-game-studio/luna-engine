//! What object and array literals, their spreads and patterns, and tagged templates need at
//! run time.

use crate::atom::{Atom, Name, Symbol};
use crate::bytecode::Code;
use crate::heap::{Ref, Value};
use crate::object::{Descriptor, Flags, JsObject, Object};
use crate::runtime::{Exception, Runtime};

impl Runtime {
    /// Appends `value` to an array a literal is making.
    pub(crate) fn array_append(&mut self, array: &Object, value: Value) -> Result<(), Exception> {
        let length = self.array_length(array);
        let Some(key) = Name::index(length) else {
            return Err(self.range_error("an array literal has fewer than 2^31 elements"));
        };
        self.define_own_property(array, &key, &Descriptor::data(value, Flags::ALL))?;
        Ok(())
    }

    /// ECMA-262's CopyDataProperties: the own enumerable properties of `source` become
    /// properties of `target`, but for the keys `excluded` holds. A unit of fuel a property.
    pub(crate) fn copy_data_properties(
        &mut self,
        target: &Value,
        source: &Value,
        excluded: &[Value],
    ) -> Result<(), Exception> {
        if source.is_undefined() || source.is_null() {
            return Ok(());
        }
        let target = target
            .to_ref::<JsObject>()
            .expect("an object the code made");
        let from = self.to_object(source)?;
        let mut skip = Vec::with_capacity(excluded.len());
        for key in excluded {
            skip.push(self.to_property_key(key)?.atom());
        }
        let receiver: Value = from.clone().into();
        for key in self.own_property_keys(&from)? {
            self.charge(1)?;
            if skip.contains(&key.atom()) {
                continue;
            }
            let own = self.get_own_property(&from, key.atom())?;
            if own.is_some_and(|own| own.enumerable == Some(true)) {
                let value = self.get(&from, key.atom(), &receiver)?;
                self.create_data_property(&target, &key, value)?;
            }
        }
        Ok(())
    }

    /// ECMA-262's SetFunctionName for a function defined under a computed key: `key`'s
    /// text, `[description]` for a symbol, after `prefix`.
    pub(crate) fn set_function_name(
        &mut self,
        function: &Value,
        key: &Value,
        prefix: &str,
    ) -> Result<(), Exception> {
        let name = match Symbol::from_value(key) {
            Some(symbol) => match symbol.description() {
                Some(description) => {
                    let (open, close) = (self.string("["), self.string("]"));
                    let named = self.concat(&open, description)?;
                    self.concat(&named, &close)?
                }
                None => self.string(""),
            },
            None => self.to_string(key)?,
        };
        let name = match prefix.is_empty() {
            true => name,
            false => {
                let prefix = self.string(prefix);
                self.concat(&prefix, &name)?
            }
        };
        let function = function
            .to_ref::<JsObject>()
            .expect("a function the code made");
        let descriptor = Descriptor::data(name.into(), Flags::CONFIGURABLE);
        self.define_own_property(&function, &Name::fixed(Atom::NAME), &descriptor)?;
        Ok(())
    }

    /// ECMA-262's GetTemplateObject: the frozen array of a tagged template's strings with
    /// its frozen `raw`, one per site and realm.
    pub(crate) fn template_object(&mut self, code: &Ref<Code>, index: u32) -> Value {
        let site: Value = code.clone().into();
        let key = (site.bits(), index);
        let realm = self.realm();
        if let Some(found) = self.heap.get(&realm).template(key) {
            return found;
        }
        let (cooked, raw) = code.template(index);
        let cooked: Vec<Value> = cooked
            .iter()
            .map(|string| string.clone().map_or(Value::UNDEFINED, Value::from))
            .collect();
        let raw: Vec<Value> = raw.iter().cloned().map(Value::from).collect();
        let (template, raw) = (self.new_array(cooked), self.new_array(raw));
        self.freeze(&raw).expect("an array the engine made freezes");
        let raw = Descriptor::data(raw.into(), Flags::NONE);
        let key = self.word("raw");
        self.define_own_property(&template, &key, &raw)
            .expect("an array the engine made takes a property");
        self.freeze(&template)
            .expect("an array the engine made freezes");
        let template: Value = template.into();
        let realm = self.realm();
        self.heap
            .get_mut(&realm)
            .add_template(code.clone(), index, template.clone());
        self.heap.reaccount(&realm);
        template
    }
}
