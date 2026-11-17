//! `Intl.ListFormat` (ECMA-402 clause 14) over `icu_list`: conjunctions, disjunctions and unit
//! lists, long, short and narrow.

use icu_list::ListFormatter;
use icu_list::options::{ListFormatterOptions, ListLength};
use writeable::{Part, PartsWrite, Writeable};

use super::negotiate;
use super::options;
use super::{Member, Slots};
use crate::atom::{Atom, Name};
use crate::builtins::arg;
use crate::heap::{Ref, Value};
use crate::limits::BYTES_PER_UNIT;
use crate::object::{Call, Completion, JsObject, Object};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Room, Runtime};
use crate::string::{JsString, StringBuilder};

/// What a `ListFormat` holds.
pub struct ListFormatSlots {
    locale: String,
    kind: &'static str,
    style: &'static str,
    formatter: ListFormatter,
}

pub(super) fn install(rt: &mut Runtime, intl: &Object) {
    rt.intl_constructor(
        intl,
        "ListFormat",
        0,
        None,
        construct,
        Intrinsic::IntlListFormatPrototype,
        &[("supportedLocalesOf", 1, supported_locales_of)],
        &[
            Member::Method("format", 1, format),
            Member::Method("formatToParts", 1, format_to_parts),
            Member::Method("resolvedOptions", 0, resolved_options),
        ],
    );
}

fn supported_locales_of(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    negotiate::supported_locales_of(call.rt, args)
}

/// `new Intl.ListFormat(locales, options)`.
fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let new_target = call.new_target.clone();
    let rt = &mut *call.rt;
    let requested = negotiate::canonicalize_locale_list(rt, &arg(args, 0))?;
    let options = options::get_options_object(rt, &arg(args, 1))?;
    let matcher = negotiate::matcher(rt, &options)?;
    let default = rt.default_locale();
    let resolved = negotiate::resolve(
        &|locale: &super::locale::Locale| rt.intl_data.available(locale),
        &requested,
        &matcher,
        &[],
        &[],
        &|_, _| Vec::new(),
        &default,
    );
    let kind = options::get_string(
        rt,
        &options,
        "type",
        &["conjunction", "disjunction", "unit"],
        Some("conjunction"),
    )?;
    let style = options::get_string(
        rt,
        &options,
        "style",
        &["long", "short", "narrow"],
        Some("long"),
    )?;
    let (kind, style) = (
        pick(kind, &["conjunction", "disjunction", "unit"]),
        pick(style, &["long", "short", "narrow"]),
    );
    rt.charge(super::DATA_UNITS)?;
    let formatter = formatter(&rt.intl_data, &resolved.data_locale, kind, style)
        .ok_or_else(|| super::no_data(rt, "ListFormat"))?;
    let slots = ListFormatSlots {
        locale: resolved.locale.to_string(),
        kind,
        style,
        formatter,
    };
    Ok(rt
        .new_intl(
            &new_target,
            Intrinsic::IntlListFormatPrototype,
            Slots::ListFormat(Box::new(slots)),
        )?
        .into())
}

/// The value of `values` that `chosen` names; the first when it names none.
pub(crate) fn pick(chosen: Option<String>, values: &[&'static str]) -> &'static str {
    values
        .iter()
        .find(|value| chosen.as_deref() == Some(**value))
        .copied()
        .unwrap_or(values[0])
}

/// ICU4X's list formatter of `kind` and `style` for `locale` from `data`, or the root
/// locale's; `None` when the data has neither.
pub(crate) fn formatter(
    data: &super::Data,
    locale: &super::locale::Locale,
    kind: &str,
    style: &str,
) -> Option<ListFormatter> {
    let length = match style {
        "short" => ListLength::Short,
        "narrow" => ListLength::Narrow,
        _ => ListLength::Wide,
    };
    let options = ListFormatterOptions::default().with_length(length);
    let prefs: icu_list::ListFormatterPreferences = locale.into();
    let made = match kind {
        "disjunction" => ListFormatter::try_new_or_unstable(data, prefs, options),
        "unit" => ListFormatter::try_new_unit_unstable(data, prefs, options),
        _ => ListFormatter::try_new_and_unstable(data, prefs, options),
    };
    made.or_else(|_| ListFormatter::try_new_and_unstable(data, Default::default(), options))
        .ok()
}

fn slots_of<'a>(
    rt: &'a mut Runtime,
    this: &'a Value,
    method: &str,
) -> Result<&'a ListFormatSlots, Exception> {
    if !matches!(rt.intl_slots(this), Some(Slots::ListFormat(_))) {
        return Err(rt.type_error(&format!(
            "Intl.ListFormat.prototype.{method} needs an Intl.ListFormat"
        )));
    }
    match rt.intl_slots(this) {
        Some(Slots::ListFormat(slots)) => Ok(slots),
        _ => unreachable!("checked above"),
    }
}

/// StringListFromIterable: the strings `iterable` gives, a `TypeError` for anything else.
/// An array and a string are walked directly while luna-js has no `Symbol.iterator` on
/// them; any other object through its `Symbol.iterator`, closed when it gives a non-string.
/// With the room the list takes, to be held as long as it is.
fn string_list(
    rt: &mut Runtime,
    iterable: &Value,
) -> Result<(Vec<JsString>, Ref<Room>), Exception> {
    let mut room = rt.room(0)?;
    let list = strings_of(rt, iterable, &mut room)?;
    Ok((list, room))
}

/// The strings of [`string_list`], with `room` grown as the list grows.
fn strings_of(
    rt: &mut Runtime,
    iterable: &Value,
    room: &mut Ref<Room>,
) -> Result<Vec<JsString>, Exception> {
    if iterable.is_undefined() {
        return Ok(Vec::new());
    }
    let method = match iterable.is_null() {
        true => Value::UNDEFINED,
        false => rt.get_v(iterable, Name::fixed(Atom::SYMBOL_ITERATOR).atom())?,
    };
    let mut list = Vec::new();
    // The list counts against the memory cap before it grows, for as long as it is held.
    let mut push = |rt: &mut Runtime, list: &mut Vec<JsString>, text: JsString| {
        list.push(text);
        if list.len().is_power_of_two() {
            *room = rt.room(list.len() as u64 * 2 * Room::VALUE)?;
        }
        Ok::<(), Exception>(())
    };
    if method.is_undefined() || method.is_null() {
        if let Some(text) = JsString::from_value(iterable) {
            let _copy = rt.room(2 * text.len() as u64)?;
            let units: Vec<u16> = text.units().collect();
            let mut at = 0;
            while at < units.len() {
                let width = match (units[at], units.get(at + 1)) {
                    (0xD800..=0xDBFF, Some(0xDC00..=0xDFFF)) => 2,
                    _ => 1,
                };
                rt.charge(1)?;
                let text = JsString::from_utf16(&mut rt.heap, &units[at..at + width]);
                push(rt, &mut list, text)?;
                at += width;
            }
            return Ok(list);
        }
        let array = match rt.is_array(iterable)? {
            true => iterable.to_ref::<JsObject>(),
            false => None,
        };
        let Some(array) = array else {
            return Err(rt.type_error("the list is not iterable"));
        };
        let length = rt.length_of(&array)?;
        for index in 0..length {
            rt.charge(1)?;
            let element = rt.element(&array, index)?;
            match JsString::from_value(&element) {
                Some(text) => push(rt, &mut list, text)?,
                None => return Err(rt.type_error("a list holds strings only")),
            }
        }
        return Ok(list);
    }
    if !rt.is_callable(&method) {
        return Err(rt.type_error("the list's Symbol.iterator is not a function"));
    }
    let iterator = rt.call(&method, iterable, &[])?;
    if iterator.to_ref::<JsObject>().is_none() {
        return Err(rt.type_error("the list's iterator is not an object"));
    }
    let next_key = rt.name("next");
    let next = rt.get_v(&iterator, next_key.atom())?;
    loop {
        rt.charge(1)?;
        let result = rt.call(&next, &iterator, &[])?;
        if result.to_ref::<JsObject>().is_none() {
            return Err(rt.type_error("the iterator's result is not an object"));
        }
        let done_key = rt.name("done");
        let done = rt.get_v(&result, done_key.atom())?;
        if rt.to_boolean(&done) {
            return Ok(list);
        }
        let value_key = rt.name("value");
        let value = rt.get_v(&result, value_key.atom())?;
        match JsString::from_value(&value) {
            Some(text) => push(rt, &mut list, text)?,
            None => {
                let error = rt.type_error("a list holds strings only");
                // IteratorClose: the iterator's return runs, and the error stands whatever it
                // does, but for an end of the run, which ends the call as well.
                let return_key = rt.name("return");
                let closed = match rt.get_v(&iterator, return_key.atom()) {
                    Ok(close) if rt.is_callable(&close) => {
                        rt.call(&close, &iterator, &[]).map(drop)
                    }
                    Ok(_) => Ok(()),
                    Err(thrown) => Err(thrown),
                };
                return match closed {
                    Err(thrown) if thrown.terminated.is_some() => Err(thrown),
                    _ => Err(error),
                };
            }
        }
    }
}

/// A sink for a formatted list's parts: elements and literals in order.
#[derive(Default)]
struct Collect {
    element: bool,
    out: Vec<(bool, String)>,
}

impl core::fmt::Write for Collect {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        match self.out.last_mut() {
            // An element's text goes to its part, a literal's to the literal before it.
            Some((element, so_far)) if *element == self.element => so_far.push_str(text),
            _ if text.is_empty() => {}
            _ => self.out.push((self.element, text.to_string())),
        }
        Ok(())
    }
}

impl PartsWrite for Collect {
    type SubPartsWrite = Collect;

    fn with_part(
        &mut self,
        part: Part,
        mut f: impl FnMut(&mut Self::SubPartsWrite) -> core::fmt::Result,
    ) -> core::fmt::Result {
        if part != icu_list::parts::ELEMENT {
            return f(self);
        }
        // Each element is a part of its own, even beside another.
        self.out.push((true, String::new()));
        self.element = true;
        let result = f(self);
        self.element = false;
        result
    }
}

/// The bytes the host holds for each part while a list is formatted and its parts made into
/// objects: its text's header in each of the lists that hold it, and what an object holds
/// beyond its accounted size, 173 a part measured.
const PART_BYTES: u64 = 192;

/// A part of a formatted list: its type and its text.
type ListPart = (&'static str, JsString);

/// CreatePartsFromList: the parts of `list` as `slots` joins it, each element the string
/// itself; charged a unit a part and a unit per 64 code units. The room for the parts, two
/// for each element, and for two copies of their text is taken first, and given back with
/// the parts to be held as long as they are.
fn partition(
    rt: &mut Runtime,
    slots_value: &Value,
    list: &[JsString],
) -> Result<(Vec<ListPart>, Ref<Room>), Exception> {
    let length: usize = list.iter().map(JsString::len).sum();
    rt.charge(2 * list.len() as u64 + length as u64 / BYTES_PER_UNIT)?;
    let room = rt.room(2 * list.len() as u64 * PART_BYTES + length as u64 * 6)?;
    let mut texts: Vec<String> = Vec::with_capacity(list.len());
    texts.extend(
        list.iter()
            .map(|text| String::from_utf16_lossy(&text.units().collect::<Vec<_>>())),
    );
    let slots = slots_of(rt, slots_value, "format")?;
    let mut sink = Collect {
        out: Vec::with_capacity(2 * list.len()),
        ..Collect::default()
    };
    let _ = slots
        .formatter
        .format(texts.iter().map(String::as_str))
        .write_to_parts(&mut sink);
    let mut elements = list.iter();
    let mut parts = Vec::with_capacity(sink.out.len());
    for (element, text) in sink.out {
        match element {
            true => {
                let original = elements.next().cloned().unwrap_or_else(|| rt.string(""));
                parts.push(("element", original));
            }
            false => parts.push(("literal", rt.string(&text))),
        }
    }
    Ok((parts, room))
}

fn format(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    slots_of(call.rt, &this, "format")?;
    let (list, _list_room) = string_list(call.rt, &arg(args, 0))?;
    let (parts, _room) = partition(call.rt, &this, &list)?;
    let length: usize = parts.iter().map(|(_, text)| text.len()).sum();
    let bytes = call.rt.string_room(length, false)?;
    call.rt.charge(bytes / BYTES_PER_UNIT)?;
    let mut builder = StringBuilder::new();
    for (_, text) in &parts {
        builder.push_string(text);
    }
    Ok(builder.finish(&mut call.rt.heap).into())
}

fn format_to_parts(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    slots_of(call.rt, &this, "formatToParts")?;
    let (list, _list_room) = string_list(call.rt, &arg(args, 0))?;
    let (parts, _room) = partition(call.rt, &this, &list)?;
    let mut objects = Vec::with_capacity(parts.len());
    let (element, literal): (Value, Value) = (
        call.rt.string("element").into(),
        call.rt.string("literal").into(),
    );
    for (kind, text) in parts {
        let object = call.rt.new_object();
        let kind = if kind == "element" {
            &element
        } else {
            &literal
        };
        call.rt.put_named(&object, "type", kind.clone())?;
        call.rt.put_named(&object, "value", text.into())?;
        objects.push(object.into());
    }
    Ok(call.rt.new_array(objects).into())
}

fn resolved_options(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let slots = slots_of(rt, &this, "resolvedOptions")?;
    let texts = [
        ("locale", slots.locale.clone()),
        ("type", slots.kind.to_string()),
        ("style", slots.style.to_string()),
    ];
    let object = rt.new_object();
    for (name, text) in texts {
        let value = rt.string(&text).into();
        rt.put_named(&object, name, value)?;
    }
    Ok(object.into())
}
