//! The call compiled code runs in, its chunk, and the faults it returns.

use luna_abi::{Host, status};

/// A record a layout describes, as compiled code holds it: a `repr(C)` struct of numbers,
/// entities and byte arrays whose padding is fields of its own, so that every byte is a value's
/// and every bit pattern is a value.
///
/// # Safety
/// The type must be such a struct.
pub unsafe trait Plain: Copy {}

/// The bytes of record `v`.
pub fn bytes<T: Plain>(v: &T) -> &[u8] {
    // SAFETY: `Plain` records have every byte initialised.
    unsafe { std::slice::from_raw_parts((v as *const T).cast::<u8>(), size_of::<T>()) }
}

/// A record of zeros.
pub fn zeroed<T: Plain>() -> T {
    // SAFETY: every bit pattern of a `Plain` record is a value.
    unsafe { std::mem::zeroed() }
}

/// The bytes of record `v`, to write.
fn bytes_mut<T: Plain>(v: &mut T) -> &mut [u8] {
    // SAFETY: as `bytes`; any bytes written are a value.
    unsafe { std::slice::from_raw_parts_mut((v as *mut T).cast::<u8>(), size_of::<T>()) }
}

/// What a `throw` that is not a `Status` throws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Throw {
    Error,
    RangeError,
    TypeError,
}

impl Throw {
    pub fn name(self) -> &'static str {
        match self {
            Throw::Error => "Error",
            Throw::RangeError => "RangeError",
            Throw::TypeError => "TypeError",
        }
    }
}

/// Why compiled code stopped, at fallible site `site` of the library's description: a thrown
/// `Status` (the caller's status), any other throw (`PANIC`, which faults the module, with
/// the message the interpreted code makes), or a host call that failed (its status, with the
/// host's reason).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    pub status: i32,
    pub site: u32,
    /// Empty for a failed host call: the host keeps the reason.
    pub message: String,
}

impl Fault {
    /// `throw new Status(code, message)`.
    pub fn status(site: u32, code: i32, message: String) -> Fault {
        Fault {
            status: code,
            site,
            message,
        }
    }

    /// `throw new <kind>(message)`.
    pub fn throw(site: u32, kind: Throw, message: &str) -> Fault {
        Fault {
            status: status::PANIC,
            site,
            message: format!("{}: {message}", kind.name()),
        }
    }

    /// Rust function `name` of the module's Rust part returned status `code`: the status the
    /// script side throws, with the reason of the host call that failed, if one did.
    pub fn rust(name: &str, code: i32) -> Fault {
        Fault::status(luna_abi::RUST_SITE, code, rust_message(name, code))
    }

    /// A host call that returned `code`.
    pub fn host(site: u32, code: i32) -> Fault {
        Fault {
            status: code,
            site,
            message: String::new(),
        }
    }
}

fn rust_message(name: &str, code: i32) -> String {
    let status = status::name(code).unwrap_or("FAILED");
    format!("`{name}` of the module's Rust part returned {status}")
}

/// Rust function `name` of the module's Rust part, called by interpreted code, returned status
/// `code`: tells the host why, as [`Fault::rust`] does for compiled code, and gives the status.
pub fn rust_failed(host: Host, name: &str, code: i32) -> i32 {
    host.fail(code, luna_abi::RUST_SITE, &rust_message(name, code));
    code
}

/// How deep calls between a module's Rust and script parts may nest on one thread: each
/// call from Rust into an exported script function counts one, and a call past the bound
/// faults the module with `LIMIT`. [`STACK_MARGIN`] bounds the stack the calls take too.
pub const MAX_NESTED: u32 = 64;

/// The native stack reserved for an entry into the JavaScript backend.
pub const SCRIPT_STACK: usize = 512 * 1024;

/// The thread's stack a call from the Rust part into an exported script function needs
/// left: an interpreter entry's [`SCRIPT_STACK`] and the host's frames around it. Below it the
/// call faults the module with `LIMIT`, where the thread's stack would overflow and abort the
/// process.
pub const STACK_MARGIN: usize = SCRIPT_STACK + 128 * 1024;

/// The stack budget shared by compiled recursion and trampolines on a thread.
const MAX_RECURSION: u32 = 512;
// A trampoline keeps Rust and JavaScript frames live through exception handling.
const TRAMPOLINE_COST: u32 = MAX_RECURSION / MAX_NESTED;

thread_local! {
    static NESTED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static RECURSION: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// The bounds of this thread's stack, once looked up.
    static STACK: Option<Stack> = stack_bounds();
}

/// A native thread has a stack size. On wasm32, only the low address is known.
#[derive(Clone, Copy)]
struct Stack {
    bottom: usize,
    size: Option<usize>,
}

/// How many bytes of the current thread's stack are left below the caller's frame, where the
/// platform says where the stack ends.
pub fn stack_left() -> Option<usize> {
    let here = 0u8;
    let sp = std::hint::black_box(&here) as *const u8 as usize;
    STACK.with(|stack| sp.checked_sub(stack.as_ref()?.bottom))
}

/// The configured stack size of the current native thread, when the platform provides it.
pub fn stack_size() -> Option<usize> {
    STACK.with(|stack| stack.as_ref()?.size)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn stack_bounds() -> Option<Stack> {
    let mut attr = std::mem::MaybeUninit::<libc::pthread_attr_t>::uninit();
    let (mut addr, mut size) = (std::ptr::null_mut(), 0);
    // SAFETY: `pthread_getattr_np` initializes `attr`, which is read and destroyed only then.
    unsafe {
        if libc::pthread_getattr_np(libc::pthread_self(), attr.as_mut_ptr()) != 0 {
            return None;
        }
        let r = libc::pthread_attr_getstack(attr.as_ptr(), &mut addr, &mut size);
        libc::pthread_attr_destroy(attr.as_mut_ptr());
        (r == 0).then_some(Stack {
            bottom: addr as usize,
            size: Some(size),
        })
    }
}

#[cfg(target_vendor = "apple")]
fn stack_bounds() -> Option<Stack> {
    // SAFETY: both read the calling thread's own attributes.
    let (top, size) = unsafe {
        let me = libc::pthread_self();
        (
            libc::pthread_get_stackaddr_np(me) as usize,
            libc::pthread_get_stacksize_np(me),
        )
    };
    Some(Stack {
        bottom: top.checked_sub(size)?,
        size: Some(size),
    })
}

// rustc links a wasm32 module with its stack first, from its size down to address 0.
#[cfg(target_arch = "wasm32")]
fn stack_bounds() -> Option<Stack> {
    Some(Stack {
        bottom: 0,
        size: None,
    })
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple",
    target_arch = "wasm32"
)))]
fn stack_bounds() -> Option<Stack> {
    None
}

/// A live compiled recursive call or a trampoline back to JavaScript.
pub struct Frame(u32, std::marker::PhantomData<*const ()>);

impl Frame {
    /// Enter a recursive compiled function at the caller's source position.
    pub fn enter(site: u32) -> Result<Self, Fault> {
        Self::reserve(site, 1, STACK_MARGIN - SCRIPT_STACK)
    }

    fn reserve(site: u32, cost: u32, margin: usize) -> Result<Self, Fault> {
        let depth = RECURSION.get() + cost;
        if depth > MAX_RECURSION || stack_left().is_some_and(|left| left < margin) {
            return Err(Fault::throw(
                site,
                Throw::RangeError,
                "Maximum call stack size exceeded",
            ));
        }
        RECURSION.set(depth);
        Ok(Self(cost, std::marker::PhantomData))
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        RECURSION.set(RECURSION.get() - self.0);
    }
}

/// A call from the Rust part into exported script function `name` in progress: see
/// [`MAX_NESTED`] and [`STACK_MARGIN`].
pub struct Nested(());

impl Nested {
    /// Counts the call; past the bound, or with less than [`STACK_MARGIN`] of the thread's
    /// stack left, tells the host why and gives `LIMIT`.
    pub fn enter(host: Host, name: &str) -> Result<Nested, i32> {
        let depth = NESTED.get();
        let why = if depth >= MAX_NESTED {
            format!(
                "calls between the module's Rust and script parts nest deeper than \
                 {MAX_NESTED}, at `{name}`"
            )
        } else if stack_left().is_some_and(|left| left < STACK_MARGIN) {
            format!(
                "calls between the module's Rust and script parts leave less than {} KiB \
                 of the thread's stack, which a call into the script part may take, at \
                 `{name}`",
                STACK_MARGIN / 1024
            )
        } else {
            NESTED.set(depth + 1);
            return Ok(Nested(()));
        };
        host.fail(status::LIMIT, luna_abi::RUST_SITE, &why);
        Err(status::LIMIT)
    }
}

impl Drop for Nested {
    fn drop(&mut self) {
        NESTED.set(NESTED.get() - 1);
    }
}

/// The entity exported script function `name` returned as `v` to the Rust part: refused,
/// as the interpreted function's check refuses it, when `v` is no entity's bits.
pub fn entity_result(host: Host, name: &str, v: f64) -> Result<u64, i32> {
    if v.fract() == 0.0 && (0.0..18_446_744_073_709_551_616.0).contains(&v) {
        return Ok(v as u64);
    }
    let why = format!(
        "TypeError: `{name}` returns an entity to the module's Rust part, and returned {}",
        crate::num_to_string(v)
    );
    host.fail(status::PANIC, luna_abi::RUST_SITE, &why);
    Err(status::PANIC)
}

/// Turns compiled code's result into the status its entry point returns, telling the host
/// why first when it failed.
pub fn finish<T>(cx: &Call, r: Result<T, Fault>) -> Result<T, i32> {
    r.map_err(|f| {
        cx.host.fail(f.status, f.site, &f.message);
        f.status
    })
}

/// The call of the host compiled code runs in: a chunk, a capability or an entry.
pub struct Call {
    host: Host,
    /// The module's cell block, once the call took it.
    cells: Option<*const std::cell::Cell<f64>>,
}

impl Call {
    pub fn new(host: Host) -> Call {
        Call { host, cells: None }
    }

    pub fn host(&self) -> Host {
        self.host
    }

    /// The capture record of the callback this call runs, valid while the call is.
    ///
    /// ```compile_fail
    /// // The record does not outlive the call.
    /// fn keep(cx: luna_js_rt::Call) -> luna_js_rt::Reader<'static> {
    ///     cx.closure(0).ok().unwrap()
    /// }
    /// ```
    pub fn closure(&self, site: u32) -> Result<Reader<'_>, Fault> {
        let bytes = self.host.closure().map_err(|s| Fault::host(site, s))?;
        Ok(Reader::new(bytes))
    }

    /// `throw new Status(code, message)` at `site`.
    pub fn status(&self, site: u32, code: i32, message: String) -> Fault {
        Fault::status(site, code, message)
    }

    /// `throw new <kind>(message)` at `site`.
    pub fn throw(&self, site: u32, kind: Throw, message: &str) -> Fault {
        Fault::throw(site, kind, message)
    }

    /// Component `component` of `entity`, as `chunk.get` and `cx.get` read it: `None`
    /// when the entity has none.
    pub fn read<T: Copy>(
        &mut self,
        site: u32,
        entity: f64,
        component: u32,
    ) -> Result<Option<T>, Fault> {
        let mut v = std::mem::MaybeUninit::<T>::uninit();
        // SAFETY: the host writes exactly `size_of::<T>()` bytes or none.
        let dst =
            unsafe { std::slice::from_raw_parts_mut(v.as_mut_ptr() as *mut u8, size_of::<T>()) };
        // SAFETY: the host wrote the component's bytes; `T` is its layout.
        Ok((self.read_bytes(site, entity, component, dst)?).then(|| unsafe { v.assume_init() }))
    }

    /// [`Call::read`] into `dst`, the bytes of the component's layout: false, and nothing
    /// written, when the entity has none.
    pub fn read_bytes(
        &mut self,
        site: u32,
        entity: f64,
        component: u32,
        dst: &mut [u8],
    ) -> Result<bool, Fault> {
        match self
            .host
            .get(Entity::checked(site, entity)?, component, dst)
        {
            Ok(()) => Ok(true),
            Err(status::NOT_FOUND) => Ok(false),
            Err(s) => Err(Fault::host(site, s)),
        }
    }

    /// `chunk.events(channel, cursor)`: the channel's events from `cursor` on, checked as the
    /// interpreted call checks them: the system's declaration first, then the cursor, a whole
    /// number from 0 up.
    pub fn events<T: Plain>(
        &mut self,
        site: u32,
        channel: u32,
        cursor: f64,
    ) -> Result<Events<T>, Fault> {
        self.events_as(site, channel, cursor, size_of::<T>(), |bytes| {
            let mut r: T = zeroed();
            bytes_mut(&mut r).copy_from_slice(bytes);
            r
        })
    }

    /// [`Call::events`] of records of `size` bytes, each as its bytes.
    pub fn events_bytes(
        &mut self,
        site: u32,
        channel: u32,
        cursor: f64,
        size: usize,
    ) -> Result<Events<Vec<u8>>, Fault> {
        self.events_as(site, channel, cursor, size, <[u8]>::to_vec)
    }

    fn events_as<T>(
        &mut self,
        site: u32,
        channel: u32,
        cursor: f64,
        size: usize,
        record: impl Fn(&[u8]) -> T,
    ) -> Result<Events<T>, Fault> {
        let valid = cursor >= 0.0 && cursor.fract() == 0.0;
        let mut next = if valid { cursor as u64 } else { 0 };
        let events = self.host.read_events(channel, &mut next);
        let events = events.map_err(|s| Fault::host(site, s))?;
        if !valid {
            let why = format!("{cursor} is not an event cursor");
            return Err(Fault::status(site, status::INVALID, why));
        }
        let mut out = Events {
            site,
            records: Vec::with_capacity(events.len()),
            heads: Vec::with_capacity(events.len()),
            next: next as f64,
        };
        for e in events {
            if e.record.len() != size {
                return Err(Fault::host(site, status::INVALID));
            }
            out.records.push(record(&e.record));
            out.heads
                .push((e.seq as f64, e.step as f64, e.resimulating));
        }
        Ok(out)
    }

    /// The module's `n` cells: the captured numbers its callbacks write, which live as long
    /// as the module's load.
    fn cells(&mut self, site: u32, n: usize) -> Result<&[std::cell::Cell<f64>], Fault> {
        let p = match self.cells {
            Some(p) => p,
            None => {
                let p = self.host.cells().map_err(|s| Fault::host(site, s))?;
                *self.cells.insert(p.cast())
            }
        };
        // SAFETY: the host's block holds the `n` numbers the library's description lists, is
        // valid for the call, and nothing else reads or writes it while the call runs. A
        // `Cell<f64>` is laid out as an `f64`.
        Ok(unsafe { std::slice::from_raw_parts(p, n) })
    }

    /// Cell `k` of the module's `n`.
    pub fn cell(&mut self, site: u32, n: usize, k: usize) -> Result<f64, Fault> {
        Ok(self.cells(site, n)?[k].get())
    }

    /// Writes cell `k` of the module's `n`.
    pub fn set_cell(&mut self, site: u32, n: usize, k: usize, v: f64) -> Result<(), Fault> {
        self.cells(site, n)?[k].set(v);
        Ok(())
    }

    /// `commands.spawn([[C, values], …])`: the entity the spawn reserved.
    pub fn spawn(&mut self, site: u32, parts: &[(u32, &[u8])]) -> Result<f64, Fault> {
        let e = self.host.spawn_entity(parts);
        e.map(|e| e as f64).map_err(|s| Fault::host(site, s))
    }

    /// `commands.insert(entity, C, values)`.
    pub fn insert(
        &mut self,
        site: u32,
        entity: f64,
        component: u32,
        bytes: &[u8],
    ) -> Result<(), Fault> {
        let e = Entity::checked(site, entity)?;
        self.host
            .insert(e, component, bytes)
            .map_err(|s| Fault::host(site, s))
    }

    /// Updates the listed fields of the component.
    pub fn set(
        &mut self,
        site: u32,
        entity: f64,
        component: u32,
        fields: &[u32],
        record: &[u8],
    ) -> Result<(), Fault> {
        let mut args = Vec::with_capacity(16 + fields.len() * 4 + record.len());
        args.extend(entity.to_le_bytes());
        args.extend(component.to_le_bytes());
        args.extend((fields.len() as u32).to_le_bytes());
        for field in fields {
            args.extend(field.to_le_bytes());
        }
        args.extend(record);
        self.host
            .call_script(luna_abi::SCRIPT_SET, &args, &mut [])
            .map(drop)
            .map_err(|status| Fault::host(site, status))
    }

    /// `commands.remove(entity, C)`.
    pub fn remove(&mut self, site: u32, entity: f64, component: u32) -> Result<(), Fault> {
        let e = Entity::checked(site, entity)?;
        (self.host.remove(e, component)).map_err(|s| Fault::host(site, s))
    }

    /// `commands.despawn(entity)`.
    pub fn despawn(&mut self, site: u32, entity: f64) -> Result<(), Fault> {
        let e = Entity::checked(site, entity)?;
        self.host.despawn(e).map_err(|s| Fault::host(site, s))
    }

    /// `commands.attach(child, parent)`.
    pub fn attach(&mut self, site: u32, child: f64, parent: f64) -> Result<(), Fault> {
        let (c, p) = (
            Entity::checked(site, child)?,
            Entity::checked(site, parent)?,
        );
        self.host
            .attach(c, p, None)
            .map_err(|s| Fault::host(site, s))
    }

    /// `commands.detach(entity)`.
    pub fn detach(&mut self, site: u32, entity: f64) -> Result<(), Fault> {
        let e = Entity::checked(site, entity)?;
        self.host.detach(e).map_err(|s| Fault::host(site, s))
    }

    /// Entry `entry` of the table behind wrapper `api` with `input`: its output record, which
    /// the host fills from zeros.
    pub fn api_call<I: Plain, O: Plain>(
        &mut self,
        site: u32,
        api: u32,
        entry: u32,
        input: &I,
    ) -> Result<O, Fault> {
        let mut out: O = zeroed();
        self.api_call_bytes(site, api, entry, bytes(input), bytes_mut(&mut out))?;
        Ok(out)
    }

    /// [`Call::api_call`] over the records' bytes; `output` is zeroed first.
    pub fn api_call_bytes(
        &mut self,
        site: u32,
        api: u32,
        entry: u32,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<(), Fault> {
        output.fill(0);
        let r = self.host.api_call(api, entry, input, output);
        r.map_err(|s| Fault::host(site, s))
    }

    /// `chunk.send(channel, record)`.
    pub fn send(&mut self, site: u32, channel: u32, record: &[u8]) -> Result<(), Fault> {
        self.host
            .send_event(channel, record, &[])
            .map_err(|s| Fault::host(site, s))
    }

    /// Whether `entity` holds the tag named `tag`.
    pub fn has_tag(&mut self, site: u32, entity: f64, tag: &str) -> Result<bool, Fault> {
        let args = [&entity.to_le_bytes()[..], tag.as_bytes()].concat();
        self.host
            .call_script(luna_abi::SCRIPT_HAS_TAG, &args, &mut [])
            .map(|result| result == 1)
            .map_err(|status| Fault::host(site, status))
    }

    /// A call of interpreted function `function` whose result is not used, through the
    /// trampoline.
    pub fn call_script(&mut self, site: u32, function: u32, args: &[u8]) -> Result<(), Fault> {
        let _frame = Frame::reserve(site, TRAMPOLINE_COST, STACK_MARGIN)?;
        let r = self.host.call_script(function, args, &mut []);
        r.map(drop).map_err(|s| Fault::host(site, s))
    }
}

/// The rows of one chunk a compiled system runs over.
pub struct Chunk<'a> {
    raw: luna_abi::Chunk<'a>,
}

impl<'a> Chunk<'a> {
    pub fn new(raw: luna_abi::Chunk<'a>) -> Chunk<'a> {
        Chunk { raw }
    }

    pub fn len(&self) -> usize {
        self.raw.len()
    }

    pub fn is_empty(&self) -> bool {
        self.raw.is_empty()
    }

    /// `chunk.entity(i)`.
    pub fn entity(&self, i: usize) -> f64 {
        self.raw.entities()[i] as f64
    }

    /// `(chunk.dt, chunk.step)`.
    pub fn time(&self, site: u32) -> Result<(f64, f64), Fault> {
        let t = self.raw.host.chunk_time();
        t.map(|(dt, step)| (dt, step as f64))
            .map_err(|s| Fault::host(site, s))
    }

    /// The column of query term `term`.
    ///
    /// # Safety
    /// `T` must be the term's component layout.
    pub unsafe fn column<T>(&self, term: usize) -> &'a [T] {
        unsafe { self.raw.column(term) }
    }

    /// The column of a `write` or `writeMarked` query term.
    ///
    /// # Safety
    /// As for [`Chunk::column`]; the slice must not be taken twice at once.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn column_mut<T>(&self, term: usize) -> &'a mut [T] {
        unsafe { self.raw.column_mut(term) }
    }

    /// Marks row `i` written in the `writeMarked` terms, as a marked view's setter does.
    pub fn mark(&self, site: u32, i: usize) -> Result<(), Fault> {
        self.raw.mark_changed(i).map_err(|s| Fault::host(site, s))
    }
}

/// An entity in a record: its number as a script holds it, stored as a script's view stores
/// it (the low 32 bits of the number, then the next 32).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct Entity(pub u64);

impl Entity {
    /// The entity number `x` names as an argument of a host call, checked as the interpreted
    /// call checks it: a whole number above 0 and below 2^53 (0 is never an entity). Anything
    /// else fails the call with the interpreted call's status and message.
    pub fn checked(site: u32, x: f64) -> Result<u64, Fault> {
        if x > 0.0 && x.fract() == 0.0 && x < 9_007_199_254_740_992.0 {
            return Ok(x as u64);
        }
        Err(Fault::status(
            site,
            status::INVALID,
            format!("{x} is not an entity"),
        ))
    }

    /// The entity number `x` stored in an entity field, wrapped as a typed array wraps it.
    pub fn from_number(x: f64) -> Entity {
        let low = crate::to_uint32(x);
        let high = crate::to_uint32((x / 4294967296.0).floor());
        Entity(u64::from(high) << 32 | u64::from(low))
    }

    pub fn number(self) -> f64 {
        self.0 as f64
    }
}

/// Reads values encoded by type, little-endian, in order: what crosses between the host and
/// compiled code (arguments, results, capture records).
pub struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { bytes, at: 0 }
    }

    fn take<const N: usize>(&mut self) -> Result<[u8; N], i32> {
        let b = self
            .bytes
            .get(self.at..self.at + N)
            .ok_or(status::INVALID)?;
        self.at += N;
        Ok(b.try_into().expect("N bytes"))
    }

    /// A number, an entity or a symbol.
    pub fn number(&mut self) -> Result<f64, i32> {
        self.take().map(f64::from_le_bytes)
    }

    pub fn boolean(&mut self) -> Result<bool, i32> {
        self.take::<1>().map(|b| b[0] != 0)
    }

    /// A record of its layout's bytes.
    pub fn record<T: Plain>(&mut self) -> Result<T, i32> {
        let mut v: T = zeroed();
        let n = size_of::<T>();
        let b = self
            .bytes
            .get(self.at..self.at + n)
            .ok_or(status::INVALID)?;
        bytes_mut(&mut v).copy_from_slice(b);
        self.at += n;
        Ok(v)
    }

    /// A handle's id, or a context's or chunk's slot.
    pub fn id(&mut self) -> Result<u32, i32> {
        self.take().map(u32::from_le_bytes)
    }
}

thread_local! {
    /// The result of the last call that did not fit its buffer, until the host takes it.
    static PENDING: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The events one `chunk.events` read, in order.
pub struct Events<T> {
    /// Where they were read.
    site: u32,
    records: Vec<T>,
    /// Per event its `seq`, `step` and `resimulating`.
    heads: Vec<(f64, f64, bool)>,
    next: f64,
}

impl<T> Events<T> {
    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// The cursor to read from next.
    pub fn next(&self) -> f64 {
        self.next
    }

    /// The fault of reading event `i`, which is none of those read. The compiler proves each
    /// number it passes; one it got wrong fails the module where the events were read.
    fn none(&self, i: usize) -> Fault {
        let n = self.records.len();
        let why = format!("event {i} is none of the {n} read");
        Fault::throw(self.site, Throw::RangeError, &why)
    }

    fn head(&self, i: usize) -> Result<&(f64, f64, bool), Fault> {
        self.heads.get(i).ok_or_else(|| self.none(i))
    }

    pub fn seq(&self, i: usize) -> Result<f64, Fault> {
        self.head(i).map(|h| h.0)
    }

    pub fn step(&self, i: usize) -> Result<f64, Fault> {
        self.head(i).map(|h| h.1)
    }

    pub fn resimulating(&self, i: usize) -> Result<bool, Fault> {
        self.head(i).map(|h| h.2)
    }

    pub fn record(&self, i: usize) -> Result<&T, Fault> {
        self.records.get(i).ok_or_else(|| self.none(i))
    }
}

/// Writes values encoded by type into a result buffer. A result longer than the buffer is
/// kept whole for the host to take with a buffer of its length.
pub struct Writer<'a> {
    out: &'a mut [u8],
    at: usize,
    /// The whole result, once it is past the buffer.
    past: Vec<u8>,
}

impl<'a> Writer<'a> {
    pub fn new(out: &'a mut [u8]) -> Writer<'a> {
        Writer {
            out,
            at: 0,
            past: Vec::new(),
        }
    }

    fn put(&mut self, b: &[u8]) -> Result<(), i32> {
        if self.past.is_empty() {
            if let Some(to) = self.out.get_mut(self.at..self.at + b.len()) {
                to.copy_from_slice(b);
                self.at += b.len();
                return Ok(());
            }
            self.past.extend_from_slice(&self.out[..self.at]);
        }
        self.past.extend_from_slice(b);
        Ok(())
    }

    /// The result's length. One longer than the buffer was not written to it: the host calls
    /// function [`Writer::PENDING`] with a buffer of that length for it.
    pub fn finish(self) -> usize {
        if self.past.is_empty() {
            return self.at;
        }
        let n = self.past.len();
        PENDING.with(|p| *p.borrow_mut() = self.past);
        n
    }

    /// The function id that names no function: a call of it copies the result the last call
    /// kept into `out`.
    pub const PENDING: u32 = u32::MAX;

    /// The result the last call kept, copied to `out`: its length.
    pub fn pending(out: &mut [u8]) -> Result<usize, i32> {
        PENDING.with(|p| {
            let p = std::mem::take(&mut *p.borrow_mut());
            out.get_mut(..p.len())
                .ok_or(status::LIMIT)?
                .copy_from_slice(&p);
            Ok(p.len())
        })
    }

    pub fn number(&mut self, x: f64) -> Result<(), i32> {
        self.put(&x.to_le_bytes())
    }

    pub fn boolean(&mut self, b: bool) -> Result<(), i32> {
        self.put(&[u8::from(b)])
    }

    pub fn id(&mut self, id: u32) -> Result<(), i32> {
        self.put(&id.to_le_bytes())
    }

    /// A record as its layout's bytes.
    pub fn record<T: Plain>(&mut self, v: &T) -> Result<(), i32> {
        self.put(bytes(v))
    }

    /// Values encoded already.
    pub fn bytes(&mut self, b: &[u8]) -> Result<(), i32> {
        self.put(b)
    }

    /// How many bytes were written.
    pub fn len(&self) -> usize {
        self.at.max(self.past.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_event_that_was_not_read_is_a_fault_at_the_read_and_no_panic() {
        let events = Events {
            site: 7,
            records: vec![1.5f64],
            heads: vec![(4.0, 2.0, true)],
            next: 5.0,
        };
        assert_eq!(events.record(0), Ok(&1.5));
        assert_eq!(events.seq(0), Ok(4.0));
        assert_eq!(events.step(0), Ok(2.0));
        assert_eq!(events.resimulating(0), Ok(true));
        let fault = Fault::throw(7, Throw::RangeError, "event 1 is none of the 1 read");
        assert_eq!(events.record(1), Err(fault.clone()));
        assert_eq!(events.seq(1), Err(fault.clone()));
        assert_eq!(events.step(1), Err(fault.clone()));
        assert_eq!(events.resimulating(1), Err(fault));
    }
}
