//! ECMA-402 12th edition over ICU4X: the `Intl` object, its constructors, and what the
//! locale-sensitive methods of `String`, `Number`, `BigInt` and `Date` call.
//!
//! Each Intl object keeps its resolved options and the ICU4X formatter it made in its class,
//! [`Slots`]. ICU4X's data is the crates' compiled data: a constructor that loads data is
//! charged [`DATA_UNITS`] units of fuel, and what it keeps counts in the object's accounted
//! size. Every formatter is charged as it works: a unit for each code unit it reads in blocks
//! of 64, each part it makes, each comparison.
//!
//! Which of `NumberFormat`'s options and which constructors stand on ICU4X's experimental
//! components (`icu_experimental` and the `unstable` parts of the 2.4 crates), so that the next
//! ICU4X update knows what to test again: compact notation (`icu_decimal`'s compact formatter),
//! the currency, percent and unit patterns of `NumberFormat`, plural ranges for
//! `PluralRules.prototype.selectRange` (`icu_plurals`), and the data of `DisplayNames`,
//! `RelativeTimeFormat` and `DurationFormat`.

#![forbid(unsafe_code)]

pub mod case;
pub mod collator;
pub mod datetime;
pub mod decimal;
pub mod display_names;
pub mod duration;
pub mod list;
pub mod locale;
pub mod negotiate;
pub mod number;
pub mod options;
pub mod plural;
pub mod provider;
pub mod relative_time;
pub mod segmenter;
pub mod timezone;

pub use provider::Data;
#[cfg(all(feature = "intl-export", not(target_arch = "wasm32")))]
pub use provider::export_blob;

use crate::atom::{Atom, Name};
use crate::heap::{Tracer, Value};
use crate::limits::BYTES_PER_UNIT;
use crate::object::{Call, Class, Completion, Descriptor, Flags, JsObject, NativeFn, Object};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};
use crate::string::JsString;

/// The fuel a constructor pays for the data it loads.
pub const DATA_UNITS: u64 = 256;

/// The code units a unit of fuel pays for where ICU4X walks a text: a comparison or a
/// segmentation, whose worst inputs take a few times a loop's unit per 16.
pub const TEXT_UNITS: u64 = 4;

/// The error of a constructor the runtime's Intl data has nothing for, not even the root
/// locale's: a web build whose blob was not given.
pub(crate) fn no_data(rt: &mut Runtime, service: &str) -> Exception {
    rt.range_error(&format!(
        "Intl has no data for {service}: the build's Intl data was not loaded"
    ))
}

/// What an Intl object holds: its kind and its internal slots.
pub enum Slots {
    Locale(locale::LocaleSlots),
    NumberFormat(Box<number::NumberFormatSlots>),
    PluralRules(Box<plural::PluralRulesSlots>),
    Collator(Box<collator::CollatorSlots>),
    DateTimeFormat(Box<datetime::DateTimeFormatSlots>),
    ListFormat(Box<list::ListFormatSlots>),
    RelativeTimeFormat(Box<relative_time::RelativeTimeFormatSlots>),
    DisplayNames(Box<display_names::DisplayNamesSlots>),
    DurationFormat(Box<duration::DurationFormatSlots>),
    Segmenter(segmenter::SegmenterSlots),
    Segments(Box<segmenter::SegmentsSlots>),
    SegmentIterator(segmenter::SegmentIteratorSlots),
}

impl Slots {
    /// The values the slots keep alive.
    pub(crate) fn trace(&self, tracer: &mut Tracer<'_>) {
        match self {
            Slots::NumberFormat(slots) => slots.trace(tracer),
            Slots::Collator(slots) => slots.trace(tracer),
            Slots::DateTimeFormat(slots) => slots.trace(tracer),
            Slots::Segments(slots) => slots.trace(tracer),
            Slots::SegmentIterator(slots) => slots.trace(tracer),
            Slots::RelativeTimeFormat(slots) => slots.trace(tracer),
            Slots::Locale(_)
            | Slots::PluralRules(_)
            | Slots::ListFormat(_)
            | Slots::DisplayNames(_)
            | Slots::DurationFormat(_)
            | Slots::Segmenter(_) => {}
        }
    }

    /// The bytes the slots add to the object's accounted size: the formatter and the data
    /// it keeps.
    pub(crate) fn accounted(&self) -> u64 {
        match self {
            Slots::Locale(slots) => locale::bytes(&slots.locale),
            Slots::NumberFormat(_) => 3072,
            Slots::PluralRules(_) => 512,
            Slots::Collator(_) => 1536,
            Slots::DateTimeFormat(_) => 8192,
            Slots::ListFormat(_) => 768,
            Slots::RelativeTimeFormat(_) => 512,
            Slots::DisplayNames(_) => 2048,
            Slots::DurationFormat(_) => 6144,
            Slots::Segmenter(_) | Slots::SegmentIterator(_) => 256,
            Slots::Segments(slots) => 128 + slots.accounted(),
        }
    }
}

/// Makes `Intl` and its constructors, and records it as the intrinsic `%Intl%`.
pub(crate) fn install(rt: &mut Runtime) {
    let intl = rt.new_object();
    rt.set_intrinsic(Intrinsic::Intl, intl.clone().into());
    let fallback = rt.new_symbol(Some("IntlLegacyConstructedSymbol"));
    rt.set_intrinsic(Intrinsic::IntlFallbackSymbol, fallback.into());
    rt.methods(
        &intl,
        &[
            ("getCanonicalLocales", 1, get_canonical_locales),
            ("supportedValuesOf", 1, supported_values_of),
        ],
    );
    locale::install(rt, &intl);
    number::install(rt, &intl);
    collator::install(rt, &intl);
    datetime::install(rt, &intl);
    plural::install(rt, &intl);
    list::install(rt, &intl);
    relative_time::install(rt, &intl);
    display_names::install(rt, &intl);
    segmenter::install(rt, &intl);
    duration::install(rt, &intl);
    // Last, as official QuickJS has it.
    let tag = rt.string("Intl").into();
    rt.define(
        &intl,
        &Name::fixed(Atom::SYMBOL_TO_STRING_TAG),
        tag,
        Flags::CONFIGURABLE,
    );
}

/// ChainNumberFormat and ChainDateTimeFormat, ECMA-402's legacy constructor: called on an
/// instance of `constructor`, the format `made` is defined on it under
/// %Intl%.[[FallbackSymbol]] and the instance returned; otherwise `made`.
pub(crate) fn chain(
    rt: &mut Runtime,
    made: Value,
    constructor: Intrinsic,
    this: &Value,
) -> Completion {
    let target = rt.intrinsic(constructor);
    let Some(object) = this.to_ref::<JsObject>() else {
        return Ok(made);
    };
    if !rt.ordinary_has_instance(&target, this)? {
        return Ok(made);
    }
    let symbol = rt.intrinsic(Intrinsic::IntlFallbackSymbol);
    let key = rt.to_property_key(&symbol)?;
    let descriptor = Descriptor::data(made, Flags::NONE);
    if !rt.define_own_property(&object, &key, &descriptor)? {
        return Err(rt.type_error("the legacy-constructed format cannot be defined"));
    }
    Ok(this.clone())
}

/// UnwrapNumberFormat and UnwrapDateTimeFormat: for an instance of `constructor` without
/// the slots `has` looks for, the format under %Intl%.[[FallbackSymbol]]; else `value`.
pub(crate) fn unwrap(
    rt: &mut Runtime,
    value: Value,
    constructor: Intrinsic,
    has: fn(&Slots) -> bool,
) -> Result<Value, Exception> {
    let Some(object) = value.to_ref::<JsObject>() else {
        return Err(rt.type_error("the format is not an object"));
    };
    if rt.intl_slots(&value).is_some_and(has) {
        return Ok(value);
    }
    let target = rt.intrinsic(constructor);
    if !rt.ordinary_has_instance(&target, &value)? {
        return Ok(value);
    }
    let symbol = rt.intrinsic(Intrinsic::IntlFallbackSymbol);
    let key = rt.to_property_key(&symbol)?;
    rt.get(&object, key.atom(), &value)
}

/// A property of an Intl prototype: a method, or an accessor with a getter.
pub(crate) enum Member {
    Method(&'static str, u32, NativeFn),
    Getter(&'static str, NativeFn),
}

impl Runtime {
    /// The Intl slots of `value`, when it is an Intl object.
    pub(crate) fn intl_slots<'a>(&'a self, value: &'a Value) -> Option<&'a Slots> {
        match self.heap.payload::<JsObject>(value).map(JsObject::class) {
            Some(Class::Intl(slots)) => Some(slots),
            _ => None,
        }
    }

    /// A new Intl object whose prototype is that of `new_target`, or the intrinsic
    /// `default`, with `slots`: the work of loading its data is charged first.
    pub(crate) fn new_intl(
        &mut self,
        new_target: &Value,
        default: Intrinsic,
        slots: Slots,
    ) -> Result<Object, Exception> {
        let proto = self.prototype_from_constructor(new_target, default)?;
        Ok(self.intl_object(&proto, slots))
    }

    /// A new Intl object whose prototype is `proto`, with `slots`.
    pub(crate) fn intl_object(&mut self, proto: &Value, slots: Slots) -> Object {
        self.alloc_object(proto, Vec::new(), Vec::new(), Class::Intl(Box::new(slots)))
    }

    /// Gives `intl` a constructor called `name`, which `new` runs `construct` for and a
    /// call `call`, with the static methods `statics`, and whose prototype, the intrinsic
    /// `prototype`, has `members`. The keys are in official QuickJS's order: the statics
    /// before `prototype`, and the members before `constructor` and the tag.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn intl_constructor(
        &mut self,
        intl: &Object,
        name: &str,
        length: u32,
        call: Option<NativeFn>,
        construct: NativeFn,
        prototype: Intrinsic,
        statics: &[(&str, u32, NativeFn)],
        members: &[Member],
    ) -> Object {
        let proto = self.new_object();
        self.set_intrinsic(prototype, proto.clone().into());
        let call = call.unwrap_or(needs_new);
        let constructor = self.native_constructor(name, length, call, construct, Value::UNDEFINED);
        self.methods(&constructor, statics);
        for member in members {
            match member {
                Member::Method(name, length, method) => {
                    self.method(&proto, name, *length, *method);
                }
                Member::Getter(name, get) => self.getter(&proto, name, *get),
            }
        }
        self.link(&constructor, &proto);
        let tag = format!("Intl.{name}");
        let tag = self.string(&tag).into();
        self.define(
            &proto,
            &Name::fixed(Atom::SYMBOL_TO_STRING_TAG),
            tag,
            Flags::CONFIGURABLE,
        );
        let key = self.name(name);
        self.define(
            intl,
            &key,
            constructor.clone().into(),
            crate::builtins::HIDDEN,
        );
        constructor
    }

    /// The text of a string an Intl operation reads as ASCII (a tag, a code, an option's
    /// value): `None` when it has a unit outside ASCII. Reading it is charged a unit per
    /// 64 code units, and the copy is counted against the memory cap while it is made.
    pub(crate) fn ascii(&mut self, string: &JsString) -> Result<Option<String>, Exception> {
        let length = string.len() as u64;
        self.charge(length / BYTES_PER_UNIT)?;
        if string.units().any(|unit| unit >= 0x80) {
            return Ok(None);
        }
        let _room = self.room(length)?;
        Ok(Some(
            string.units().map(|unit| unit as u8 as char).collect(),
        ))
    }

    /// A property of `object` by its name.
    pub(crate) fn get_named(&mut self, object: &Object, name: &str) -> Completion {
        let key = self.name(name);
        self.get(object, key.atom(), &object.clone().into())
    }

    /// Gives `object` the data property `name`, writable, enumerable and configurable.
    pub(crate) fn put_named(
        &mut self,
        object: &Object,
        name: &str,
        value: Value,
    ) -> Result<(), Exception> {
        let key = self.name(name);
        self.create_data_property(object, &key, value)
    }

    /// An array of strings.
    pub(crate) fn string_array(&mut self, texts: &[String]) -> Object {
        let values = texts.iter().map(|text| self.string(text).into()).collect();
        self.new_array(values)
    }
}

/// The constructors of Intl throw when called without `new`, but `DateTimeFormat`,
/// `NumberFormat` and `Collator`, which take their own call.
fn needs_new(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Err(call.rt.type_error("an Intl constructor needs new"))
}

/// `Intl.getCanonicalLocales(locales)`.
fn get_canonical_locales(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let list = negotiate::canonicalize_locale_list(rt, &crate::builtins::arg(args, 0))?;
    let texts: Vec<String> = list.iter().map(ToString::to_string).collect();
    Ok(rt.string_array(&texts).into())
}

/// `Intl.supportedValuesOf(key)`.
fn supported_values_of(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let key = rt.to_string(&crate::builtins::arg(args, 0))?;
    let key = rt.ascii(&key)?.unwrap_or_default();
    let data = rt.intl_data.clone();
    let Some(texts) = negotiate::supported_values(&data, &key) else {
        return Err(rt.range_error("Intl.supportedValuesOf takes calendar, collation, currency, numberingSystem, timeZone or unit"));
    };
    rt.charge(texts.len() as u64)?;
    Ok(rt.string_array(&texts).into())
}
