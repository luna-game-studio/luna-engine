//! `Atomics`: indivisible operations on the integer elements of typed arrays, and agents
//! waiting on a shared buffer's lanes: `wait` blocks the thread, `waitAsync` settles a
//! promise through the job queue, `notify` wakes either.
//!
//! The waiters of every runtime of the process are in one list, by the lane they wait on. A
//! blocked waiter sleeps on its own condition variable, which `notify`, its timeout and its
//! runtime's [`Terminator`](crate::limits::Terminator) wake: it burns no fuel. An async
//! waiter's settlement goes to its runtime's inbox, which the runtime takes between jobs; a
//! finite timeout is the host's timer to keep.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::array_buffer::{Buffer, Data, Element, View, bigint_bits};
use super::{arg, number};
use crate::atom::{Atom, Name};
use crate::heap::{Ref, SharedBlock, Value};
use crate::object::{Call, Completion, Flags, JsObject, Object};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Room, Runtime};

/// A lane every agent can name: where its shared block is, and the lane's byte in it.
type Lane = (usize, usize);

/// One waiting in the list.
enum Waiter {
    /// A thread blocked in `Atomics.wait`, or sleeping where its terminator can wake it.
    Blocked(Arc<Sleeper>),
    /// A `waitAsync` promise: its runtime's inbox and its number there. It holds the block,
    /// so that no other block takes the lane's address while it waits.
    Async {
        inbox: Arc<Inbox>,
        id: u64,
        _block: Arc<SharedBlock>,
    },
}

/// A blocked thread.
struct Sleeper {
    woken: Condvar,
    /// Whether `notify` took it off the list; written under the list's lock.
    notified: AtomicBool,
    /// Its runtime's stop flag.
    stop: Arc<AtomicBool>,
}

/// The waiters of every runtime, by lane, each lane's in the order they began.
static WAITERS: Mutex<BTreeMap<Lane, VecDeque<Waiter>>> = Mutex::new(BTreeMap::new());

/// What the process holds for a pending `waitAsync` beyond its promise and its result, at
/// most, counted for each wait whatever its lane: its waiter (32 bytes), its lane's entry in
/// the list when it is the lane's first (a share of a tree node, 96 with the node half full,
/// and the lane's first slot), its entry in its runtime's table of pending waits (25, twice
/// that when the table has just doubled), and its settlement in the inbox (16).
const WAIT_BYTES: u64 = 320;

/// A lane's queue, made for its first waiter: most lanes have one.
fn lane_queue() -> VecDeque<Waiter> {
    VecDeque::with_capacity(1)
}

/// The lanes of sleepers no `notify` names: the first field of a real lane is an address.
static SLEEPS: AtomicU64 = AtomicU64::new(0);

fn waiters() -> MutexGuard<'static, BTreeMap<Lane, VecDeque<Waiter>>> {
    // The list is left whole at every step a panic could interrupt.
    WAITERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The blocked thread of each runtime that has one, by where its stop flag is: a runtime
/// blocks one thread at a time. Changed only under the list's lock, after it.
static BLOCKED: Mutex<BTreeMap<usize, Arc<Sleeper>>> = Mutex::new(BTreeMap::new());

fn blocked() -> MutexGuard<'static, BTreeMap<usize, Arc<Sleeper>>> {
    BLOCKED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Wakes the blocked thread of the runtime whose stop flag is `stop`, which was just set.
/// The list's lock is taken first, so a thread about to block sees the flag or the wake.
pub(crate) fn wake_stopped(stop: &Arc<AtomicBool>) {
    let _waiters = waiters();
    if let Some(sleeper) = blocked().get(&Arc::as_ptr(stop).addr()) {
        sleeper.woken.notify_one();
    }
}

/// Where a runtime's async waits settle: what was notified or timed out, until the runtime
/// takes it.
#[derive(Default)]
pub(crate) struct Inbox {
    /// Each settled wait's number, and whether it was notified rather than timed out.
    settled: Mutex<Vec<(u64, bool)>>,
    posted: Condvar,
}

impl Inbox {
    fn post(&self, id: u64, notified: bool) {
        let mut settled = self.settled.lock().unwrap_or_else(|p| p.into_inner());
        settled.push((id, notified));
        self.posted.notify_all();
    }
}

/// A runtime's waits: whether its thread may block, and the promises of its async waits.
#[derive(Default)]
pub(crate) struct Waits {
    pub(crate) can_block: bool,
    inbox: Arc<Inbox>,
    /// Each pending wait's promise, with its room under the cap.
    pending: HashMap<u64, (Value, Ref<Room>)>,
    next: u64,
}

impl Drop for Waits {
    /// Takes the runtime's async waiters off the list: nothing settles them any more.
    fn drop(&mut self) {
        let mut waiters = waiters();
        waiters.retain(|_, lane| {
            lane.retain(|waiter| {
                !matches!(waiter, Waiter::Async { inbox, .. } if Arc::ptr_eq(inbox, &self.inbox))
            });
            !lane.is_empty()
        });
    }
}

/// The bytes of a `SharedArrayBuffer`, for another runtime on any thread to hold.
#[derive(Clone)]
pub struct SharedBytes {
    block: Arc<SharedBlock>,
    /// The most bytes a growable buffer may grow to.
    max: Option<usize>,
}

impl SharedBytes {
    /// How many hold the bytes: the buffers of every runtime, these and their clones, and
    /// the waits on them. The bytes are freed when the last lets go.
    pub fn holders(&self) -> usize {
        Arc::strong_count(&self.block)
    }
}

/// The end of an `Atomics.waitAsync` timeout, which the host was asked to keep: fired, it
/// settles the wait as timed out when nothing notified it first.
pub struct Timer {
    inbox: Arc<Inbox>,
    lane: Lane,
    id: u64,
}

impl Timer {
    /// Settles the wait as timed out, unless it was notified first; its runtime takes the
    /// settlement before its next job, from any thread this is called on.
    pub fn fire(self) {
        let mut waiters = waiters();
        let Some(lane) = waiters.get_mut(&self.lane) else {
            return;
        };
        let mine = |waiter: &Waiter| {
            matches!(waiter, Waiter::Async { inbox, id, .. }
                if *id == self.id && Arc::ptr_eq(inbox, &self.inbox))
        };
        if let Some(at) = lane.iter().position(mine) {
            lane.remove(at);
            if lane.is_empty() {
                waiters.remove(&self.lane);
            }
            self.inbox.post(self.id, false);
        }
    }
}

/// How a blocked thread woke.
enum Woken {
    Notified,
    TimedOut,
    Stopped,
}

impl Runtime {
    /// Lets `Atomics.wait` block this runtime's thread: no runtime may at first, and none
    /// in wasm32, where a page's thread must not.
    pub fn set_can_block(&mut self, can_block: bool) {
        self.waits.can_block = can_block && !cfg!(target_arch = "wasm32");
    }

    /// Whether an `Atomics.waitAsync` promise of this runtime is still pending.
    pub fn has_waits(&self) -> bool {
        !self.waits.pending.is_empty()
    }

    /// Waits up to `timeout` for a pending `waitAsync` of this runtime to be notified or
    /// time out, which the next drain of the job queue then settles; whether one did.
    pub fn wait_for_settlement(&self, timeout: Duration) -> bool {
        let inbox = &self.waits.inbox;
        let settled = inbox.settled.lock().unwrap_or_else(|p| p.into_inner());
        if !self.has_waits() || cfg!(target_arch = "wasm32") {
            return !settled.is_empty();
        }
        let waited = inbox
            .posted
            .wait_timeout_while(settled, timeout, |settled| settled.is_empty());
        let (settled, _) = waited.unwrap_or_else(|p| p.into_inner());
        !settled.is_empty()
    }

    /// Fires `timer`, which the host was given, and settles its wait now when it was still
    /// waiting: its promise's jobs are then queued.
    pub fn run_timer(&mut self, timer: Timer) {
        timer.fire();
        self.take_settlements();
    }

    /// Settles the waits notified or timed out since the last time.
    pub(crate) fn take_settlements(&mut self) {
        let inbox = &self.waits.inbox;
        let settled = std::mem::take(&mut *inbox.settled.lock().unwrap_or_else(|p| p.into_inner()));
        for (id, notified) in settled {
            if let Some((promise, _room)) = self.waits.pending.remove(&id) {
                let text = if notified { "ok" } else { "timed-out" };
                let value = self.string(text).into();
                self.fulfill_promise(&promise, value);
            }
        }
    }

    /// The bytes of `value`, when it is a `SharedArrayBuffer`, for a runtime on another
    /// thread to make a buffer of with [`Runtime::shared_array_buffer`].
    pub fn shared_bytes(&self, value: &Value) -> Option<SharedBytes> {
        let buffer = self.buffer_of(value)?;
        match &buffer.data {
            Data::Shared(block) => Some(SharedBytes {
                block: block.clone(),
                max: buffer.max,
            }),
            _ => None,
        }
    }

    /// A `SharedArrayBuffer` of this runtime over `bytes`, counted in its accounted size as
    /// a buffer it made would be: the whole block, also when another runtime counts it too.
    pub fn shared_array_buffer(&mut self, bytes: &SharedBytes) -> Object {
        let buffer = Box::new(Buffer {
            data: Data::Shared(bytes.block.clone()),
            max: bytes.max,
        });
        let proto = self.intrinsic(Intrinsic::SharedArrayBufferPrototype);
        let class = crate::object::Class::ArrayBuffer(buffer);
        self.alloc_object(&proto, Vec::new(), Vec::new(), class)
    }

    /// Blocks the thread up to `timeout` milliseconds, or until the runtime's terminator
    /// stops it: then fails as a charge does.
    pub(crate) fn sleep(&mut self, timeout: f64) -> Result<(), Exception> {
        let lane = (0, SLEEPS.fetch_add(1, Ordering::Relaxed) as usize);
        let mut waiters = waiters();
        let sleeper = self.sleeper();
        waiters
            .entry(lane)
            .or_insert_with(lane_queue)
            .push_back(Waiter::Blocked(sleeper.clone()));
        match self.block(waiters, lane, &sleeper, timeout) {
            Woken::Stopped => self.charge(0),
            Woken::Notified | Woken::TimedOut => Ok(()),
        }
    }

    fn sleeper(&self) -> Arc<Sleeper> {
        Arc::new(Sleeper {
            woken: Condvar::new(),
            notified: AtomicBool::new(false),
            stop: self.terminator().0,
        })
    }

    /// Blocks on `sleeper`, which `waiters` lists at `lane`, until it is notified, the
    /// timeout ends or the runtime is stopped; takes it off the list unless notify did.
    fn block(
        &self,
        mut waiters: MutexGuard<'static, BTreeMap<Lane, VecDeque<Waiter>>>,
        lane: Lane,
        sleeper: &Arc<Sleeper>,
        timeout: f64,
    ) -> Woken {
        let deadline = Duration::try_from_secs_f64(timeout / 1000.0)
            .ok()
            .and_then(|timeout| Instant::now().checked_add(timeout));
        let flag = Arc::as_ptr(&sleeper.stop).addr();
        blocked().insert(flag, sleeper.clone());
        let woken = loop {
            if sleeper.notified.load(Ordering::Relaxed) {
                break Woken::Notified;
            }
            if sleeper.stop.load(Ordering::Relaxed) {
                break Woken::Stopped;
            }
            let now = Instant::now();
            waiters = match deadline {
                None => sleeper.woken.wait(waiters),
                Some(deadline) if deadline <= now => break Woken::TimedOut,
                Some(deadline) => match sleeper.woken.wait_timeout(waiters, deadline - now) {
                    Ok((waiters, _)) => Ok(waiters),
                    Err(poisoned) => Ok(poisoned.into_inner().0),
                },
            }
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        };
        blocked().remove(&flag);
        if let Some(list) = waiters.get_mut(&lane) {
            list.retain(|waiter| !matches!(waiter, Waiter::Blocked(s) if Arc::ptr_eq(s, sleeper)));
            if list.is_empty() {
                waiters.remove(&lane);
            }
        }
        woken
    }
}

/// What an `Atomics` function does with its element.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Read,
    Write,
    Wait,
    Notify,
}

/// ECMA-262's ValidateIntegerTypedArray and ValidateAtomicAccess: the view of the first
/// argument and the byte its element at the second starts at in the buffer. A wait needs a
/// shared buffer, and a store a buffer the host did not lend read-only.
fn access(rt: &mut Runtime, args: &[Value], what: Use) -> Result<(View, usize), Exception> {
    let object = arg(args, 0).to_ref::<JsObject>();
    let Some(view) = object.and_then(|object| rt.typed_view(&object)) else {
        return Err(rt.type_error("Atomics needs an integer typed array"));
    };
    let Some(length) = rt.typed_length(&view) else {
        return Err(rt.type_error("the typed array's buffer is detached or too short"));
    };
    let fits = match what {
        Use::Wait | Use::Notify => matches!(view.element, Element::Int32 | Element::BigInt64),
        Use::Read | Use::Write => !matches!(
            view.element,
            Element::Uint8Clamped | Element::Float16 | Element::Float32 | Element::Float64
        ),
    };
    if !fits {
        let message = match what {
            Use::Wait | Use::Notify => "Atomics waits on an Int32Array or a BigInt64Array",
            _ => "Atomics needs an integer typed array",
        };
        return Err(rt.type_error(message));
    }
    let buffer = rt.buffer(&view.buffer);
    if what == Use::Write && buffer.is_read_only() {
        return Err(rt.type_error("the typed array's buffer is read-only"));
    }
    if what == Use::Wait && !buffer.is_shared() {
        return Err(rt.type_error("Atomics waits on a SharedArrayBuffer only"));
    }
    let index = rt.to_index(&arg(args, 1))?;
    if index >= length as u64 {
        return Err(rt.range_error("the index is past the typed array's end"));
    }
    let at = view.offset + index as usize * view.element.size();
    Ok((view, at))
}

/// ECMA-262's RevalidateAtomicAccess, after a conversion that may have shrunk or detached
/// the buffer.
fn revalidate(rt: &mut Runtime, view: &View, at: usize) -> Result<(), Exception> {
    match rt.view_bytes(view) {
        None => Err(rt.type_error("the typed array's buffer is detached or too short")),
        Some(bytes) if at >= view.offset + bytes => {
            Err(rt.range_error("the index is past the typed array's end"))
        }
        Some(_) => Ok(()),
    }
}

/// Runs `operation` on the element at `at` as one indivisible step, atomically on a shared
/// buffer; what it leaves in the lane is stored. Returns the element as it was.
fn modify(rt: &mut Runtime, view: &View, at: usize, operation: impl FnOnce(&mut [u8])) -> [u8; 8] {
    let size = view.element.size();
    let mut old = [0; 8];
    if let Data::Shared(block) = &rt.buffer(&view.buffer).data {
        block.atomic(at, size, |lane| {
            old[..size].copy_from_slice(lane);
            operation(lane);
        });
        return old;
    }
    rt.buffer(&view.buffer).read(at, &mut old[..size]);
    let mut lane = old;
    operation(&mut lane[..size]);
    if lane != old {
        rt.buffer_mut(&view.buffer).write(at, &lane[..size]);
    }
    old
}

/// Applies `op` to the lane as a little-endian integer, keeping its low bytes.
fn apply(lane: &mut [u8], op: impl FnOnce(u64) -> u64) {
    let mut wide = [0; 8];
    wide[..lane.len()].copy_from_slice(lane);
    let result = op(u64::from_le_bytes(wide)).to_le_bytes();
    let size = lane.len();
    lane.copy_from_slice(&result[..size]);
}

/// ECMA-262's AtomicReadModifyWrite.
fn read_modify_write(call: &mut Call<'_>, args: &[Value], op: fn(u64, u64) -> u64) -> Completion {
    let rt = &mut *call.rt;
    let (view, at) = access(rt, args, Use::Write)?;
    let value = rt.element_bytes(view.element, &arg(args, 2))?;
    revalidate(rt, &view, at)?;
    let value = u64::from_le_bytes(value);
    let old = modify(rt, &view, at, |lane| apply(lane, |old| op(old, value)));
    Ok(rt.element_value(view.element, old))
}

fn add(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    read_modify_write(call, args, u64::wrapping_add)
}

fn and(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    read_modify_write(call, args, |old, value| old & value)
}

fn or(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    read_modify_write(call, args, |old, value| old | value)
}

fn sub(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    read_modify_write(call, args, u64::wrapping_sub)
}

fn xor(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    read_modify_write(call, args, |old, value| old ^ value)
}

fn exchange(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    read_modify_write(call, args, |_, value| value)
}

/// `Atomics.compareExchange(typedArray, index, expectedValue, replacementValue)`.
fn compare_exchange(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (view, at) = access(rt, args, Use::Write)?;
    let expected = rt.element_bytes(view.element, &arg(args, 2))?;
    let replacement = rt.element_bytes(view.element, &arg(args, 3))?;
    revalidate(rt, &view, at)?;
    let size = view.element.size();
    let old = modify(rt, &view, at, |lane| {
        if *lane == expected[..size] {
            lane.copy_from_slice(&replacement[..size]);
        }
    });
    Ok(rt.element_value(view.element, old))
}

/// `Atomics.load(typedArray, index)`.
fn load(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (view, at) = access(rt, args, Use::Read)?;
    revalidate(rt, &view, at)?;
    let old = modify(rt, &view, at, |_| {});
    Ok(rt.element_value(view.element, old))
}

/// `Atomics.store(typedArray, index, value)`: the value stored, as an integer.
fn store(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (view, at) = access(rt, args, Use::Write)?;
    let (value, bytes) = match view.element.is_bigint() {
        true => {
            let big = rt.to_bigint(&arg(args, 2))?;
            let bytes = bigint_bits(&big).to_le_bytes();
            (big.into(), bytes)
        }
        false => {
            let integer = rt.to_integer_or_infinity(&arg(args, 2))?;
            (number(integer), view.element.encode(integer))
        }
    };
    revalidate(rt, &view, at)?;
    let size = view.element.size();
    modify(rt, &view, at, |lane| lane.copy_from_slice(&bytes[..size]));
    Ok(value)
}

/// `Atomics.isLockFree(size)`: true for every size an element has, as official QuickJS
/// answers.
fn is_lock_free(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let size = call.rt.to_integer_or_infinity(&arg(args, 0))?;
    Ok(Value::boolean([1.0, 2.0, 4.0, 8.0].contains(&size)))
}

fn wait(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    do_wait(call.rt, args, false)
}

fn wait_async(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    do_wait(call.rt, args, true)
}

/// ECMA-262's DoWait.
fn do_wait(rt: &mut Runtime, args: &[Value], is_async: bool) -> Completion {
    let (view, at) = access(rt, args, Use::Wait)?;
    let expected = rt.element_bytes(view.element, &arg(args, 2))?;
    let timeout = rt.to_number(&arg(args, 3))?;
    let timeout = match timeout.is_nan() {
        true => f64::INFINITY,
        false => timeout.max(0.0),
    };
    if !is_async && !rt.waits.can_block {
        return Err(rt.type_error("Atomics.wait cannot block this thread"));
    }
    let Data::Shared(block) = &rt.buffer(&view.buffer).data else {
        unreachable!("a wait's buffer is shared");
    };
    let block = block.clone();
    let size = view.element.size();
    let lane = (block.address(), at);
    // Taken before the list's lock: the cap may end the call, and nothing is listed yet.
    let room = match is_async {
        true => Some(rt.room(WAIT_BYTES)?),
        false => None,
    };
    let mut waiters = waiters();
    let now = block.atomic(at, size, |lane| lane.to_vec());
    let outcome = if now[..] != expected[..size] {
        Some("not-equal")
    } else if is_async && timeout == 0.0 {
        Some("timed-out")
    } else {
        None
    };
    let result = match (outcome, room) {
        (Some(outcome), _) => {
            drop(waiters);
            if !is_async {
                return Ok(rt.string(outcome).into());
            }
            (false, rt.string(outcome).into())
        }
        (None, None) => {
            let sleeper = rt.sleeper();
            waiters
                .entry(lane)
                .or_insert_with(lane_queue)
                .push_back(Waiter::Blocked(sleeper.clone()));
            return match rt.block(waiters, lane, &sleeper, timeout) {
                Woken::Notified => Ok(rt.string("ok").into()),
                Woken::TimedOut => Ok(rt.string("timed-out").into()),
                Woken::Stopped => rt.charge(0).map(|()| Value::UNDEFINED),
            };
        }
        (None, Some(room)) => {
            let id = rt.waits.next;
            rt.waits.next += 1;
            let inbox = rt.waits.inbox.clone();
            waiters
                .entry(lane)
                .or_insert_with(lane_queue)
                .push_back(Waiter::Async {
                    inbox: inbox.clone(),
                    id,
                    _block: block,
                });
            drop(waiters);
            let promise = rt.new_promise();
            rt.waits.pending.insert(id, (promise.clone(), room));
            if timeout.is_finite() {
                rt.host.timer(timeout, Timer { inbox, lane, id });
            }
            (true, promise)
        }
    };
    let object = rt.new_object();
    let (is_async, value) = result;
    let key = rt.name("async");
    rt.create_data_property(&object, &key, Value::boolean(is_async))?;
    let key = rt.name("value");
    rt.create_data_property(&object, &key, value)?;
    Ok(object.into())
}

/// `Atomics.notify(typedArray, index, count)`: how many waiters it woke, from the first.
fn notify(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (view, at) = access(rt, args, Use::Notify)?;
    let count = match arg(args, 2).is_undefined() {
        true => f64::INFINITY,
        false => rt.to_integer_or_infinity(&arg(args, 2))?.max(0.0),
    };
    let Data::Shared(block) = &rt.buffer(&view.buffer).data else {
        return Ok(number(0.0));
    };
    let lane = (block.address(), at);
    let mut woken = 0u32;
    {
        let mut waiters = waiters();
        if let Some(list) = waiters.get_mut(&lane) {
            while f64::from(woken) < count
                && let Some(waiter) = list.pop_front()
            {
                match waiter {
                    Waiter::Blocked(sleeper) => {
                        sleeper.notified.store(true, Ordering::Relaxed);
                        sleeper.woken.notify_one();
                    }
                    Waiter::Async { inbox, id, .. } => inbox.post(id, true),
                }
                woken += 1;
            }
            if list.is_empty() {
                waiters.remove(&lane);
            }
        }
    }
    rt.charge(u64::from(woken))?;
    // This runtime's own waits settle at once, their jobs queued after what is queued now.
    rt.take_settlements();
    Ok(number(f64::from(woken)))
}

pub(super) fn install(rt: &mut Runtime) {
    let atomics = rt.new_object();
    rt.set_intrinsic(Intrinsic::Atomics, atomics.clone().into());
    rt.methods(
        &atomics,
        &[
            ("add", 3, add),
            ("and", 3, and),
            ("or", 3, or),
            ("sub", 3, sub),
            ("xor", 3, xor),
            ("exchange", 3, exchange),
            ("compareExchange", 4, compare_exchange),
            ("load", 2, load),
            ("store", 3, store),
            ("isLockFree", 1, is_lock_free),
            ("wait", 4, wait),
            ("waitAsync", 4, wait_async),
            ("notify", 3, notify),
        ],
    );
    let tag = rt.string("Atomics").into();
    let key = Name::fixed(Atom::SYMBOL_TO_STRING_TAG);
    rt.define(&atomics, &key, tag, Flags::CONFIGURABLE);
}
