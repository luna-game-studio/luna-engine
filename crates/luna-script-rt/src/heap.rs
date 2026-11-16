//! The values of compiled code that JavaScript holds by reference: records that are written or
//! aliased, arrays and maps. They live in a [`Heap`], the arena of one outermost call into the
//! library, and are freed together when that call returns; compiled code holds them as shared
//! references into it, so two names of one object see each other's writes.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use luna_abi::status;

use crate::{Fault, Throw};

/// A value a [`Heap`] holds.
///
/// # Safety
/// Dropping the value must not read through any reference it holds: the heap drops its values
/// in no order they can rely on.
pub unsafe trait Held {}

// SAFETY: dropping a `Vec` or a `HashMap` of `Copy` values reads none of them.
unsafe impl<T: Copy> Held for JsArray<T> {}
// SAFETY: as above.
unsafe impl<K: Copy, V: Copy> Held for JsMap<K, V> {}

/// A value the heap holds, with the function that drops and frees it.
type Slot = (*mut u8, unsafe fn(*mut u8));

/// The arena of one outermost call: every value allocated in it lives until it is dropped.
#[derive(Default)]
pub struct Heap {
    /// Each value that needs dropping, with the function that drops and frees it; a value that
    /// needs none is freed by `free` alone.
    held: RefCell<Vec<Slot>>,
}

/// A reference to a value of the call's heap.
pub type Ref<'h, T> = &'h T;

impl Heap {
    pub fn new() -> Heap {
        Heap::default()
    }

    /// `v` in the heap, until the heap is dropped.
    pub fn alloc<'h, T: Held + 'h>(&'h self, v: T) -> Ref<'h, T> {
        unsafe fn drop_box<T>(p: *mut u8) {
            // SAFETY: `p` came from `Box::<T>::into_raw` and is dropped once, by the heap.
            drop(unsafe { Box::from_raw(p.cast::<T>()) });
        }
        // An object is itself only, so each has an address of its own: a value without a size
        // is boxed with a byte, which gives it one.
        if size_of::<T>() == 0 {
            let p = Box::into_raw(Box::new((v, 0u8)));
            self.held.borrow_mut().push((p.cast(), drop_box::<(T, u8)>));
            // SAFETY: as below; a value without a size is valid at any aligned address, and
            // the pair is aligned as its first part.
            return unsafe { &*p.cast::<T>() };
        }
        let p = Box::into_raw(Box::new(v));
        self.held.borrow_mut().push((p.cast(), drop_box::<T>));
        // SAFETY: the box is freed only when the heap is dropped, which the borrow `'h` of the
        // heap outlives; nothing hands out a unique reference to it.
        unsafe { &*p }
    }
}

impl Drop for Heap {
    fn drop(&mut self) {
        for (p, free) in self.held.get_mut().drain(..) {
            // SAFETY: each pointer is a live box of the type `free` was made for, and `Held`
            // values do not read their references when dropped.
            unsafe { free(p) };
        }
    }
}

/// The most elements an array or a map of compiled code holds.
// shortcut: a longer one faults with LIMIT where the interpreter would go on until its memory
// ends; make arrays sparse past a size if a module ever needs one.
pub const MAX_LEN: usize = 1 << 24;

fn too_long(site: u32) -> Fault {
    Fault::status(
        site,
        status::LIMIT,
        format!("an array or map of compiled code holds at most {MAX_LEN} elements"),
    )
}

/// How JavaScript compares two values of one type.
pub trait JsValue: Copy {
    /// `a === b`.
    fn strict_eq(self, other: Self) -> bool;
    /// SameValueZero: as `===`, and NaN equals NaN.
    fn same_zero(self, other: Self) -> bool;
}

impl JsValue for f64 {
    fn strict_eq(self, other: f64) -> bool {
        self == other
    }

    fn same_zero(self, other: f64) -> bool {
        self == other || (self.is_nan() && other.is_nan())
    }
}

impl JsValue for bool {
    fn strict_eq(self, other: bool) -> bool {
        self == other
    }

    fn same_zero(self, other: bool) -> bool {
        self == other
    }
}

/// An object is itself only.
impl<T> JsValue for &T {
    fn strict_eq(self, other: &T) -> bool {
        std::ptr::eq(self, other)
    }

    fn same_zero(self, other: &T) -> bool {
        std::ptr::eq(self, other)
    }
}

/// `T | undefined`.
impl<T: JsValue> JsValue for Option<T> {
    fn strict_eq(self, other: Option<T>) -> bool {
        match (self, other) {
            (Some(a), Some(b)) => a.strict_eq(b),
            (None, None) => true,
            _ => false,
        }
    }

    fn same_zero(self, other: Option<T>) -> bool {
        match (self, other) {
            (Some(a), Some(b)) => a.same_zero(b),
            (None, None) => true,
            _ => false,
        }
    }
}

/// ToIntegerOrInfinity: NaN is 0, anything else loses its fraction.
fn to_integer(x: f64) -> f64 {
    if x.is_nan() { 0.0 } else { x.trunc() }
}

/// A relative position `x` (from the end when negative) among `len` elements, clamped.
fn relative(x: f64, len: usize) -> usize {
    let x = to_integer(x);
    if x < 0.0 {
        let from_end = len as f64 + x;
        if from_end > 0.0 { from_end as usize } else { 0 }
    } else if x < len as f64 {
        x as usize
    } else {
        len
    }
}

/// The element `key` names: an integer from 0 to 2^32 - 2.
pub fn index(key: f64) -> Option<usize> {
    (key.fract() == 0.0 && (0.0..=4294967294.0).contains(&key)).then_some(key as usize)
}

/// A property key that is no element, as one number: the keys `ToString` gives one text.
fn property(key: f64) -> u64 {
    if key.is_nan() {
        f64::NAN.to_bits()
    } else {
        key.to_bits()
    }
}

/// A JavaScript array of one element type. An array of `Option<T>` holds `T | undefined`; a
/// hole is `None` too, which no admitted operation tells from `undefined`.
pub struct JsArray<T> {
    items: RefCell<Vec<T>>,
    /// The properties set under keys that are no element (`a[-1]`, `a[1.5]`), by key.
    properties: RefCell<Vec<(u64, T)>>,
}

impl<T: Copy> JsArray<T> {
    /// `[items…]`.
    pub fn new<'h>(hp: &'h Heap, items: Vec<T>) -> Ref<'h, JsArray<T>> {
        hp.alloc(JsArray {
            items: RefCell::new(items),
            properties: RefCell::new(Vec::new()),
        })
    }

    /// The length `new Array(n)` takes: `n` must be a whole number from 0 below 2^32. It is
    /// checked before the value `fill` is given is evaluated.
    pub fn length(site: u32, n: f64) -> Result<usize, Fault> {
        if !(n.fract() == 0.0 && (0.0..4294967296.0).contains(&n)) {
            // The interpreter's error, with the frame of `Array` its stack starts with.
            return Err(Fault::throw(
                site,
                Throw::RangeError,
                "invalid array length\n    at Array (native)",
            ));
        }
        if n > MAX_LEN as f64 {
            return Err(too_long(site));
        }
        Ok(n as usize)
    }

    /// `new Array(n).fill(x)`, of a length `length` gave.
    pub fn filled<'h>(hp: &'h Heap, n: usize, x: T) -> Ref<'h, JsArray<T>> {
        JsArray::new(hp, vec![x; n])
    }

    /// `a.length`.
    pub fn len(&self) -> f64 {
        self.items.borrow().len() as f64
    }

    pub fn is_empty(&self) -> bool {
        self.items.borrow().is_empty()
    }

    /// Element `i`, which an iteration reads: `None` past the end.
    pub fn at(&self, i: usize) -> Option<T> {
        self.items.borrow().get(i).copied()
    }

    /// `a[key]`: `None` for `undefined`.
    pub fn get(&self, key: f64) -> Option<T> {
        match index(key) {
            Some(i) => self.at(i),
            None => {
                let p = property(key);
                let all = self.properties.borrow();
                all.iter().find(|(k, _)| *k == p).map(|(_, v)| *v)
            }
        }
    }

    /// Sets property `key`, which is no element.
    fn set_property(&self, key: f64, v: T) {
        let p = property(key);
        let mut all = self.properties.borrow_mut();
        match all.iter_mut().find(|(k, _)| *k == p) {
            Some(slot) => slot.1 = v,
            None => all.push((p, v)),
        }
    }

    /// `a[key] = v` where `key < a.length` holds: an element, or a property when `key` is no
    /// element (negative or fractional).
    pub fn set(&self, key: f64, v: T) {
        match index(key) {
            Some(i) => {
                if let Some(slot) = self.items.borrow_mut().get_mut(i) {
                    *slot = v;
                }
            }
            None => self.set_property(key, v),
        }
    }

    /// `a.push(v)`: the new length.
    pub fn push(&self, site: u32, v: T) -> Result<f64, Fault> {
        let mut items = self.items.borrow_mut();
        if items.len() >= MAX_LEN {
            return Err(too_long(site));
        }
        items.push(v);
        Ok(items.len() as f64)
    }

    /// `a.pop()`: `None` for `undefined`, of an empty array.
    pub fn pop(&self) -> Option<T> {
        self.items.borrow_mut().pop()
    }

    /// `a.slice(start, end)`; no `end` is the length.
    pub fn slice<'h>(&self, hp: &'h Heap, start: f64, end: Option<f64>) -> Ref<'h, JsArray<T>> {
        let items = self.items.borrow();
        let from = relative(start, items.len());
        let to = end.map_or(items.len(), |e| relative(e, items.len()));
        JsArray::new(hp, items.get(from..to).unwrap_or(&[]).to_vec())
    }

    /// `a.splice(start, count, …insert)`: the removed elements; no `count` is all from `start`.
    pub fn splice<'h>(
        &self,
        hp: &'h Heap,
        site: u32,
        start: f64,
        count: Option<f64>,
        insert: &[T],
    ) -> Result<Ref<'h, JsArray<T>>, Fault> {
        let mut items = self.items.borrow_mut();
        let from = relative(start, items.len());
        let rest = items.len() - from;
        let count = count.map_or(rest, |c| {
            let c = to_integer(c);
            if c > 0.0 {
                (c.min(rest as f64)) as usize
            } else {
                0
            }
        });
        if items.len() - count + insert.len() > MAX_LEN {
            return Err(too_long(site));
        }
        let removed: Vec<T> = items
            .splice(from..from + count, insert.iter().copied())
            .collect();
        Ok(JsArray::new(hp, removed))
    }

    /// `a.fill(v, start, end)`; no `end` is the length.
    pub fn fill(&self, v: T, start: f64, end: Option<f64>) {
        let mut items = self.items.borrow_mut();
        let from = relative(start, items.len());
        let to = end.map_or(items.len(), |e| relative(e, items.len()));
        if let Some(part) = items.get_mut(from..to) {
            part.fill(v);
        }
    }
}

impl<T: JsValue> JsArray<T> {
    /// Where a search from `from` starts, `None` when it is past the end.
    fn search_from(len: usize, from: f64) -> Option<usize> {
        let n = to_integer(from);
        if n >= len as f64 {
            return None;
        }
        Some(relative(n, len))
    }

    /// `a.indexOf(x, from)`: `-1` when no element is `=== x`.
    pub fn index_of(&self, x: T, from: f64) -> f64 {
        let items = self.items.borrow();
        let Some(start) = Self::search_from(items.len(), from) else {
            return -1.0;
        };
        let found = items[start..].iter().position(|v| T::strict_eq(*v, x));
        found.map_or(-1.0, |k| (start + k) as f64)
    }

    /// `a.includes(x, from)`, by SameValueZero.
    pub fn includes(&self, x: T, from: f64) -> bool {
        let items = self.items.borrow();
        let Some(start) = Self::search_from(items.len(), from) else {
            return false;
        };
        items[start..].iter().any(|v| T::same_zero(*v, x))
    }
}

impl<T: Copy> JsArray<Option<T>> {
    /// `a[key] = v` of an array of `T | undefined`: past the end the array grows, and the
    /// elements between read `undefined`.
    pub fn set_grow(&self, site: u32, key: f64, v: Option<T>) -> Result<(), Fault> {
        let Some(i) = index(key) else {
            self.set_property(key, v);
            return Ok(());
        };
        let mut items = self.items.borrow_mut();
        if i >= items.len() {
            if i >= MAX_LEN {
                return Err(too_long(site));
            }
            items.resize(i + 1, None);
        }
        items[i] = v;
        Ok(())
    }
}

/// A key of a `Map`, compared by SameValueZero.
pub trait MapKey: Copy {
    /// One number per key: NaN is one key, and `-0` is the key `0`.
    fn bits(self) -> u64;
    /// The key as the map keeps it: `-0` as `0`.
    fn kept(self) -> Self;
}

impl MapKey for f64 {
    fn bits(self) -> u64 {
        if self.is_nan() {
            f64::NAN.to_bits()
        } else if self == 0.0 {
            0
        } else {
            self.to_bits()
        }
    }

    fn kept(self) -> f64 {
        if self == 0.0 { 0.0 } else { self }
    }
}

impl MapKey for bool {
    fn bits(self) -> u64 {
        u64::from(self)
    }

    fn kept(self) -> bool {
        self
    }
}

/// A JavaScript `Map`: entries in insertion order. A deleted entry leaves its place empty, so
/// an iteration in progress skips it and still reaches every entry added after it began; the
/// empty places are taken out once they outnumber the entries, and each iteration in progress
/// keeps its place.
pub struct JsMap<K, V> {
    entries: RefCell<Vec<Option<(K, V)>>>,
    /// Where each key's entry is.
    places: RefCell<HashMap<u64, usize>>,
    size: Cell<usize>,
    /// Where each iteration in progress is, the innermost last.
    walks: RefCell<Vec<usize>>,
}

impl<K: MapKey, V: Copy> JsMap<K, V> {
    /// `new Map()`.
    pub fn new<'h>(hp: &'h Heap) -> Ref<'h, JsMap<K, V>> {
        hp.alloc(JsMap {
            entries: RefCell::new(Vec::new()),
            places: RefCell::new(HashMap::new()),
            size: Cell::new(0),
            walks: RefCell::new(Vec::new()),
        })
    }

    /// `m.get(k)`: `None` for `undefined`.
    pub fn get(&self, k: K) -> Option<V> {
        let at = *self.places.borrow().get(&k.bits())?;
        self.entries.borrow()[at].map(|(_, v)| v)
    }

    /// `m.has(k)`.
    pub fn has(&self, k: K) -> bool {
        self.places.borrow().contains_key(&k.bits())
    }

    /// `m.set(k, v)`: the map holds at most `MAX_LEN` entries.
    pub fn set(&self, site: u32, k: K, v: V) -> Result<(), Fault> {
        if let Some(&at) = self.places.borrow().get(&k.bits()) {
            self.entries.borrow_mut()[at] = Some((k.kept(), v));
            return Ok(());
        }
        if self.size.get() >= MAX_LEN {
            return Err(too_long(site));
        }
        if self.entries.borrow().len() > 2 * self.size.get() + 8 {
            self.compact();
        }
        let mut entries = self.entries.borrow_mut();
        self.places.borrow_mut().insert(k.bits(), entries.len());
        entries.push(Some((k.kept(), v)));
        self.size.set(self.size.get() + 1);
        Ok(())
    }

    /// Takes the empty places out: every entry and every iteration keeps its order.
    fn compact(&self) {
        let mut entries = self.entries.borrow_mut();
        // How many entries are before each place.
        let mut before = Vec::with_capacity(entries.len() + 1);
        let mut n = 0;
        for e in entries.iter() {
            before.push(n);
            n += usize::from(e.is_some());
        }
        before.push(n);
        for at in self.walks.borrow_mut().iter_mut() {
            *at = before[*at];
        }
        entries.retain(Option::is_some);
        let mut places = self.places.borrow_mut();
        for (at, e) in entries.iter().enumerate() {
            let (k, _) = e.expect("an entry");
            places.insert(k.bits(), at);
        }
    }

    /// `m.delete(k)`: whether it held `k`.
    pub fn delete(&self, k: K) -> bool {
        let Some(at) = self.places.borrow_mut().remove(&k.bits()) else {
            return false;
        };
        self.entries.borrow_mut()[at] = None;
        self.size.set(self.size.get() - 1);
        true
    }

    /// `m.size`.
    pub fn size(&self) -> f64 {
        self.size.get() as f64
    }

    /// An iteration over the entries, from the first: `for (const [k, v] of m)`.
    pub fn walk(&self) -> Walk<'_, K, V> {
        Walk {
            map: self,
            slot: self.start(),
        }
    }

    /// Starts an iteration over the entries, from the first: its place among the map's
    /// iterations, which [`JsMap::next_at`] moves and [`JsMap::end`] ends.
    pub fn start(&self) -> usize {
        let mut walks = self.walks.borrow_mut();
        walks.push(0);
        walks.len() - 1
    }

    /// The next entry of iteration `slot`, which it moves past; `None` at the end.
    pub fn next_at(&self, slot: usize) -> Option<(K, V)> {
        let entries = self.entries.borrow();
        let mut walks = self.walks.borrow_mut();
        let at = walks.get_mut(slot)?;
        while let Some(e) = entries.get(*at) {
            *at += 1;
            if e.is_some() {
                return *e;
            }
        }
        None
    }

    /// Ends iteration `slot` and every one started after it.
    pub fn end(&self, slot: usize) {
        self.walks.borrow_mut().truncate(slot);
    }
}

/// An iteration over a map in progress. Iterations of one map end innermost first.
pub struct Walk<'m, K, V> {
    map: &'m JsMap<K, V>,
    /// Which of the map's `walks` is this one's place.
    slot: usize,
}

impl<K: MapKey, V: Copy> Walk<'_, K, V> {
    /// The next entry, which the iteration moves past; `None` at the end.
    #[allow(clippy::should_implement_trait)] // the map changes between two entries
    pub fn next(&self) -> Option<(K, V)> {
        self.map.next_at(self.slot)
    }
}

impl<K, V> Drop for Walk<'_, K, V> {
    fn drop(&mut self) {
        self.map.walks.borrow_mut().truncate(self.slot);
    }
}
