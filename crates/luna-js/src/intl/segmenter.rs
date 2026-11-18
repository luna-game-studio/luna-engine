//! `Intl.Segmenter` (ECMA-402 clause 19) over `icu_segmenter`: grapheme clusters, words
//! (Chinese, Japanese and the scripts of Southeast Asia by dictionary) and sentences of a
//! string's UTF-16 code units, its Segments objects and their iterators.

use icu_segmenter::options::{SentenceBreakInvariantOptions, WordBreakInvariantOptions};
use icu_segmenter::{GraphemeClusterSegmenter, SentenceSegmenter, WordSegmenter};

use super::negotiate;
use super::options;
use super::{Member, Slots};
use crate::atom::{Atom, Name};
use crate::builtins::{HIDDEN, arg};
use crate::heap::{Tracer, Value};
use crate::limits::BYTES_PER_UNIT;
use crate::object::{Call, Class, Completion, Flags, JsObject, Object};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};
use crate::string::JsString;

#[derive(Clone, Copy, PartialEq)]
pub enum Granularity {
    Grapheme,
    Word,
    Sentence,
}

impl Granularity {
    fn name(self) -> &'static str {
        match self {
            Granularity::Grapheme => "grapheme",
            Granularity::Word => "word",
            Granularity::Sentence => "sentence",
        }
    }
}

/// What a `Segmenter` holds.
pub struct SegmenterSlots {
    locale: String,
    granularity: Granularity,
}

/// What a Segments object holds: the string and where its segments end, found when it is
/// made.
pub struct SegmentsSlots {
    string: Value,
    granularity: Granularity,
    /// The index each segment starts at, and the string's length last.
    breaks: Vec<u32>,
    /// Whether each segment is word-like, for word granularity.
    word_like: Vec<bool>,
}

impl SegmentsSlots {
    pub(crate) fn trace(&self, tracer: &mut Tracer<'_>) {
        tracer.value(&self.string);
    }

    /// The bytes of its list of breaks.
    pub(crate) fn accounted(&self) -> u64 {
        (self.breaks.len() * 4 + self.word_like.len()) as u64
    }
}

/// What a segment iterator holds: its Segments object and the segment it gives next.
pub struct SegmentIteratorSlots {
    segments: Value,
    next: usize,
}

impl SegmentIteratorSlots {
    pub(crate) fn trace(&self, tracer: &mut Tracer<'_>) {
        tracer.value(&self.segments);
    }
}

pub(super) fn install(rt: &mut Runtime, intl: &Object) {
    rt.intl_constructor(
        intl,
        "Segmenter",
        0,
        None,
        construct,
        Intrinsic::IntlSegmenterPrototype,
        &[("supportedLocalesOf", 1, supported_locales_of)],
        &[
            Member::Method("segment", 1, segment),
            Member::Method("resolvedOptions", 0, resolved_options),
        ],
    );
    // %IntlSegmentsPrototype%: no constructor and no tag.
    let segments = rt.new_object();
    rt.set_intrinsic(Intrinsic::IntlSegmentsPrototype, segments.clone().into());
    rt.method(&segments, "containing", 1, containing);
    let iterator = rt.native_function("[Symbol.iterator]", 0, iterate, Value::UNDEFINED);
    rt.define(
        &segments,
        &Name::fixed(Atom::SYMBOL_ITERATOR),
        iterator.into(),
        HIDDEN,
    );
    // %IntlSegmentIteratorPrototype%, which inherits %IteratorPrototype%.
    let iterator_prototype = rt.intrinsic(Intrinsic::IteratorPrototype);
    let iterator = rt.object_with_proto(&iterator_prototype);
    rt.set_intrinsic(
        Intrinsic::IntlSegmentIteratorPrototype,
        iterator.clone().into(),
    );
    rt.method(&iterator, "next", 0, next);
    let tag = rt.string("Segmenter String Iterator").into();
    rt.define(
        &iterator,
        &Name::fixed(Atom::SYMBOL_TO_STRING_TAG),
        tag,
        Flags::CONFIGURABLE,
    );
}

fn supported_locales_of(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    negotiate::supported_locales_of(call.rt, args)
}

/// `new Intl.Segmenter(locales, options)`.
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
    let granularity = options::get_string(
        rt,
        &options,
        "granularity",
        &["grapheme", "word", "sentence"],
        Some("grapheme"),
    )?;
    let granularity = match granularity.as_deref() {
        Some("word") => Granularity::Word,
        Some("sentence") => Granularity::Sentence,
        _ => Granularity::Grapheme,
    };
    let slots = SegmenterSlots {
        locale: resolved.locale.to_string(),
        granularity,
    };
    Ok(rt
        .new_intl(
            &new_target,
            Intrinsic::IntlSegmenterPrototype,
            Slots::Segmenter(slots),
        )?
        .into())
}

fn segmenter_of<'a>(
    rt: &'a mut Runtime,
    this: &'a Value,
    method: &str,
) -> Result<&'a SegmenterSlots, Exception> {
    if !matches!(rt.intl_slots(this), Some(Slots::Segmenter(_))) {
        return Err(rt.type_error(&format!(
            "Intl.Segmenter.prototype.{method} needs an Intl.Segmenter"
        )));
    }
    match rt.intl_slots(this) {
        Some(Slots::Segmenter(slots)) => Ok(slots),
        _ => unreachable!("checked above"),
    }
}

fn resolved_options(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let slots = segmenter_of(rt, &this, "resolvedOptions")?;
    let (locale, granularity) = (slots.locale.clone(), slots.granularity.name());
    let object = rt.new_object();
    let locale = rt.string(&locale).into();
    rt.put_named(&object, "locale", locale)?;
    let granularity = rt.string(granularity).into();
    rt.put_named(&object, "granularity", granularity)?;
    Ok(object.into())
}

/// The breaks of `units` for `granularity`: the index each segment starts at and the
/// length last, with whether each segment is word-like for word granularity.
fn find_breaks(units: &[u16], granularity: Granularity) -> (Vec<u32>, Vec<bool>) {
    let (mut breaks, mut word_like) = (Vec::new(), Vec::new());
    match granularity {
        Granularity::Grapheme => {
            let segmenter = GraphemeClusterSegmenter::new();
            breaks.extend(segmenter.segment_utf16(units).map(|at| at as u32));
        }
        Granularity::Sentence => {
            let segmenter = SentenceSegmenter::new(SentenceBreakInvariantOptions::default());
            breaks.extend(segmenter.segment_utf16(units).map(|at| at as u32));
        }
        Granularity::Word => {
            // The web module leaves out the dictionaries of Chinese, Japanese and the scripts
            // of South-East Asia, whose words then break by rules alone.
            #[cfg(not(target_arch = "wasm32"))]
            let segmenter = WordSegmenter::new_dictionary(WordBreakInvariantOptions::default());
            #[cfg(target_arch = "wasm32")]
            let segmenter =
                WordSegmenter::new_for_non_complex_scripts(WordBreakInvariantOptions::default());
            for (at, kind) in segmenter.segment_utf16(units).iter_with_word_type() {
                breaks.push(at as u32);
                // The type of the segment before the break, so none for the first.
                if at > 0 {
                    word_like.push(kind.is_word_like());
                }
            }
        }
    }
    if breaks.first() != Some(&0) {
        breaks.insert(0, 0);
    }
    (breaks, word_like)
}

/// `Intl.Segmenter.prototype.segment(string)`: a Segments object. Finding its segments is
/// charged a unit per half of [`super::TEXT_UNITS`] code units (a dictionary walk over CJK
/// text takes twice a comparison's time), and the list counts against the memory cap.
fn segment(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let granularity = segmenter_of(call.rt, &this, "segment")?.granularity;
    let rt = &mut *call.rt;
    let string = rt.to_string(&arg(args, 0))?;
    let length = string.len() as u64;
    rt.charge(super::DATA_UNITS + 2 * length / super::TEXT_UNITS)?;
    let room = rt.room(length * 7 + 8)?;
    let units: Vec<u16> = string.units().collect();
    let (breaks, word_like) = find_breaks(&units, granularity);
    drop(room);
    let slots = SegmentsSlots {
        string: string.into(),
        granularity,
        breaks,
        word_like,
    };
    let proto = rt.intrinsic(Intrinsic::IntlSegmentsPrototype);
    let class = Class::Intl(Box::new(Slots::Segments(Box::new(slots))));
    Ok(rt
        .alloc_object(&proto, Vec::new(), Vec::new(), class)
        .into())
}

fn segments_of<'a>(
    rt: &'a mut Runtime,
    this: &'a Value,
    method: &str,
) -> Result<&'a SegmentsSlots, Exception> {
    if !matches!(rt.intl_slots(this), Some(Slots::Segments(_))) {
        return Err(rt.type_error(&format!("{method} needs a Segments object")));
    }
    match rt.intl_slots(this) {
        Some(Slots::Segments(slots)) => Ok(slots),
        _ => unreachable!("checked above"),
    }
}

/// CreateSegmentDataObject for the segment `index` of `slots`.
fn segment_data(rt: &mut Runtime, segments: &Value, index: usize) -> Completion {
    let slots = segments_of(rt, segments, "a segment")?;
    let (start, end) = (slots.breaks[index], slots.breaks[index + 1]);
    let word_like = match slots.granularity {
        Granularity::Word => Some(slots.word_like.get(index).copied().unwrap_or(false)),
        _ => None,
    };
    let string = slots.string.clone();
    let text = JsString::from_value(&string).expect("a Segments object's string");
    rt.charge(1 + u64::from(end - start) / BYTES_PER_UNIT)?;
    let piece = text.slice(&mut rt.heap, start as usize, end as usize);
    let object = rt.new_object();
    rt.put_named(&object, "segment", piece.into())?;
    rt.put_named(&object, "index", Value::number(f64::from(start)))?;
    rt.put_named(&object, "input", string)?;
    if let Some(word_like) = word_like {
        rt.put_named(&object, "isWordLike", Value::boolean(word_like))?;
    }
    Ok(object.into())
}

/// `%IntlSegmentsPrototype%.containing(index)`.
fn containing(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    segments_of(call.rt, &this, "containing")?;
    let n = call.rt.to_integer_or_infinity(&arg(args, 0))?;
    let slots = segments_of(call.rt, &this, "containing")?;
    let length = slots.breaks.last().copied().unwrap_or(0);
    if n < 0.0 || n >= f64::from(length) {
        return Ok(Value::UNDEFINED);
    }
    let index = slots.breaks.partition_point(|&at| f64::from(at) <= n) - 1;
    segment_data(call.rt, &this, index)
}

/// `%IntlSegmentsPrototype%[Symbol.iterator]()`: a new iterator from the first segment.
fn iterate(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    segments_of(call.rt, &this, "[Symbol.iterator]")?;
    let slots = SegmentIteratorSlots {
        segments: this,
        next: 0,
    };
    let proto = call.rt.intrinsic(Intrinsic::IntlSegmentIteratorPrototype);
    let class = Class::Intl(Box::new(Slots::SegmentIterator(slots)));
    Ok(call
        .rt
        .alloc_object(&proto, Vec::new(), Vec::new(), class)
        .into())
}

/// `%IntlSegmentIteratorPrototype%.next()`.
fn next(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let Some(Slots::SegmentIterator(iterator)) = rt.intl_slots(&this) else {
        return Err(rt.type_error("next needs a segment iterator"));
    };
    let (segments, index) = (iterator.segments.clone(), iterator.next);
    let count = segments_of(rt, &segments, "next")?.breaks.len() - 1;
    let value = match index < count {
        true => {
            let object = this.to_ref::<JsObject>().expect("a segment iterator");
            if let Class::Intl(slots) = rt.heap.get_mut(&object).class_mut()
                && let Slots::SegmentIterator(iterator) = slots.as_mut()
            {
                iterator.next = index + 1;
            }
            Some(segment_data(rt, &segments, index)?)
        }
        false => None,
    };
    let result = rt.new_object();
    rt.put_named(&result, "value", value.clone().unwrap_or(Value::UNDEFINED))?;
    rt.put_named(&result, "done", Value::boolean(value.is_none()))?;
    Ok(result.into())
}
