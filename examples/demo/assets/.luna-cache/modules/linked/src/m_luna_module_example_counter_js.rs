// The module library of script module `example.counter_js`, compiled from its TypeScript by
// luna-tsc. Generated: do not edit.
#[allow(
    non_snake_case,
    non_camel_case_types,
    non_upper_case_globals,
    dead_code,
    unused_variables,
    unused_assignments,
    unused_labels,
    unused_parens,
    unreachable_code,
    clippy::all
)]
mod luna_compiled {
use luna_abi::{Compiled, Host, status};
use luna_script_rt as rt;

pub const COMPILED: Compiled = Compiled { description: DESCRIPTION, run_chunk, call };

const DESCRIPTION: &str = r#"{"build":"ec3e529ff35f0455","cells":[],"contracts":[],"enums":[],"fingerprint":"286d1e3b91ed835a","functions":[{"captures":[["Stepped","handle"]],"enums":[],"id":2147483648,"key":"counter.ts#load/system[example.counter_js.increment].run","kind":"system"},{"captures":[["input","entity"],["Gain","handle"]],"enums":[],"id":2147483649,"key":"counter.ts#load/system[example.counter_js.scale].run","kind":"system"},{"captures":[["Counter","handle"],["Scaled","handle"]],"enums":[],"id":2147483650,"key":"counter.ts#load/capability[counter_js.spawn]","kind":"handler","params":["cx",{"record":[["count","num"]]}],"result":{"record":[["entities",{"array":"num"}]]}},{"captures":[["input","entity"],["Gain","handle"]],"enums":[],"id":2147483651,"key":"counter.ts#load/capability[counter_js.gain.set]","kind":"handler","params":["cx",{"record":[["gain","num"]]}],"result":{"record":[["gain","num"]]}},{"captures":[["input","entity"],["Gain","handle"]],"enums":[],"id":2147483652,"key":"counter.ts#load/capability[counter_js.gain.get]","kind":"handler","params":["cx"],"result":{"record":[["gain","num"]]}}],"interpreted":[["counter.ts#load","construct","registers the module, which runs interpreted"]],"layouts":{"channels":[{"align":8,"fields":[{"count":1,"kind":"entity","name":"counter","offset":0},{"count":1,"kind":"u32","name":"value","offset":8}],"name":"example.counter_js::Stepped","size":16}],"components":[{"align":4,"fields":[{"count":1,"kind":"u32","name":"value","offset":0}],"name":"example.counter_js::Counter","size":4},{"align":4,"fields":[{"count":1,"kind":"u32","name":"value","offset":0}],"name":"example.counter_js::Scaled","size":4},{"align":4,"fields":[{"count":1,"kind":"u32","name":"value","offset":0}],"name":"example.counter_js::Gain","size":4}]},"luna_tsc":0,"module":"example.counter_js","sites":[["counter.ts#load/system[example.counter_js.increment].run",167],["counter.ts#load/system[example.counter_js.increment].run",0],["counter.ts#load/system[example.counter_js.scale].run",36],["counter.ts#load/system[example.counter_js.scale].run",249],["counter.ts#load/system[example.counter_js.scale].run",353],["counter.ts#load/system[example.counter_js.scale].run",0],["counter.ts#load/capability[counter_js.spawn]",106],["counter.ts#load/capability[counter_js.spawn]",238],["counter.ts#load/capability[counter_js.spawn]",252],["counter.ts#load/capability[counter_js.spawn]",0],["counter.ts#load/capability[counter_js.gain.set]",61],["counter.ts#load/capability[counter_js.gain.set]",0],["counter.ts#load/capability[counter_js.gain.get]",36],["counter.ts#load/capability[counter_js.gain.get]",0]]}"#;

/// `example.counter_js::Counter`
#[derive(Clone, Copy)]
#[repr(C)]
struct Counter {
    value: u32,
}

// SAFETY: a `repr(C)` struct of numbers and byte arrays with no implicit padding.
unsafe impl rt::Plain for Counter {}

const _: () = assert!(size_of::<Counter>() == 4);

/// `example.counter_js::Stepped`
#[derive(Clone, Copy)]
#[repr(C)]
struct Stepped {
    counter: rt::Entity,
    value: u32,
    _pad0: [u8; 4],
}

// SAFETY: a `repr(C)` struct of numbers and byte arrays with no implicit padding.
unsafe impl rt::Plain for Stepped {}

const _: () = assert!(size_of::<Stepped>() == 16);

/// `example.counter_js::Scaled`
#[derive(Clone, Copy)]
#[repr(C)]
struct Scaled {
    value: u32,
}

// SAFETY: a `repr(C)` struct of numbers and byte arrays with no implicit padding.
unsafe impl rt::Plain for Scaled {}

const _: () = assert!(size_of::<Scaled>() == 4);

/// `example.counter_js::Gain`
#[derive(Clone, Copy)]
#[repr(C)]
struct Gain {
    value: u32,
}

// SAFETY: a `repr(C)` struct of numbers and byte arrays with no implicit padding.
unsafe impl rt::Plain for Gain {}

const _: () = assert!(size_of::<Gain>() == 4);

impl Gain {
    /// The layout's defaults.
    fn defaults() -> Gain {
        let mut r: Gain = rt::zeroed();
        r.value = rt::to_uint32(1.0_f64);
        r
    }
}

#[derive(Clone, Copy)]
struct Record4 {
    count: f64,
}

#[derive(Clone, Copy)]
struct Record5<'h> {
    entities: &'h rt::JsArray<f64>,
}

#[derive(Clone, Copy)]
struct Record6 {
    gain: f64,
}

/// The captures of `counter.ts#load/system[example.counter_js.increment].run`.
struct Cap0 {
    Stepped: u32,
}

impl Cap0 {
    fn read(cx: &rt::Call, site: u32) -> Result<Cap0, rt::Fault> {
        let mut r = cx.closure(site)?;
        let fail = move |s| rt::Fault::host(site, s);
        Ok(Cap0 {
            Stepped: r.id().map_err(fail)?,
        })
    }
}

/// The captures of `counter.ts#load/system[example.counter_js.scale].run`.
struct Cap1 {
    input: f64,
    Gain: u32,
}

impl Cap1 {
    fn read(cx: &rt::Call, site: u32) -> Result<Cap1, rt::Fault> {
        let mut r = cx.closure(site)?;
        let fail = move |s| rt::Fault::host(site, s);
        Ok(Cap1 {
            input: r.number().map_err(fail)?,
            Gain: r.id().map_err(fail)?,
        })
    }
}

/// The captures of `counter.ts#load/capability[counter_js.spawn]`.
struct Cap2 {
    Counter: u32,
    Scaled: u32,
}

impl Cap2 {
    fn read(cx: &rt::Call, site: u32) -> Result<Cap2, rt::Fault> {
        let mut r = cx.closure(site)?;
        let fail = move |s| rt::Fault::host(site, s);
        Ok(Cap2 {
            Counter: r.id().map_err(fail)?,
            Scaled: r.id().map_err(fail)?,
        })
    }
}

/// The captures of `counter.ts#load/capability[counter_js.gain.set]`.
struct Cap3 {
    input: f64,
    Gain: u32,
}

impl Cap3 {
    fn read(cx: &rt::Call, site: u32) -> Result<Cap3, rt::Fault> {
        let mut r = cx.closure(site)?;
        let fail = move |s| rt::Fault::host(site, s);
        Ok(Cap3 {
            input: r.number().map_err(fail)?,
            Gain: r.id().map_err(fail)?,
        })
    }
}

/// The captures of `counter.ts#load/capability[counter_js.gain.get]`.
struct Cap4 {
    input: f64,
    Gain: u32,
}

impl Cap4 {
    fn read(cx: &rt::Call, site: u32) -> Result<Cap4, rt::Fault> {
        let mut r = cx.closure(site)?;
        let fail = move |s| rt::Fault::host(site, s);
        Ok(Cap4 {
            input: r.number().map_err(fail)?,
            Gain: r.id().map_err(fail)?,
        })
    }
}

/// counter.ts `load/system[example.counter_js.increment].run`
fn f0_run<'h>(cx: &mut rt::Call, hp: &'h rt::Heap, chunk: &rt::Chunk, cap: &Cap0) -> Result<(), rt::Fault> {
    // SAFETY: query term 0 is `Counter`'s component.
    let t0 = unsafe { chunk.column_mut::<Counter>(0) };
    // const c = chunk.write(Counter);
    // for (let i = 0; i < chunk.len; i++) {
    'l1: for l_i in 0..chunk.len() {
        // const v = c.value(i) + 1;
        let l_v: f64 = (f64::from(t0[l_i].value) + 1.0_f64);
        // c.setValue(i, v);
        t0[l_i].value = rt::to_uint32(l_v);
        // chunk.send(Stepped, { counter: chunk.entity(i), value: v });
        cx.send(0, cap.Stepped, rt::bytes(&({ let mut __t1: Stepped = rt::zeroed(); __t1.counter = rt::Entity::from_number(chunk.entity(l_i)); __t1.value = rt::to_uint32(l_v); __t1 })))?;
    }
    Ok(())
}

/// counter.ts `load/system[example.counter_js.scale].run`
fn f1_run<'h>(cx: &mut rt::Call, hp: &'h rt::Heap, chunk: &rt::Chunk, cap: &Cap1) -> Result<(), rt::Fault> {
    // SAFETY: query term 0 is `Counter`'s component.
    let t0 = unsafe { chunk.column::<Counter>(0) };
    // SAFETY: query term 1 is `Scaled`'s component.
    let t1 = unsafe { chunk.column_mut::<Scaled>(1) };
    // const gain = chunk.get(input, Gain)?.value ?? 1;
    let l_gain: f64 = (match (cx.read::<Gain>(2, cap.input, cap.Gain)?).map(|__t2| f64::from(__t2.value)) { Some(__t1) => __t1, None => 1.0_f64 });
    // const c = chunk.read(Counter), s = chunk.write(Scaled);
    // for (let i = 0; i < chunk.len; i++) {
    'l1: for l_i in 0..chunk.len() {
        // const v = c.value(i) * gain;
        let l_v: f64 = (f64::from(t0[l_i].value) * l_gain);
        // if (v > 0xffffffff) throw new RangeError(`counter ${chunk.entity(i)} times ${gain} overflows u32`);
        if (l_v > 4294967295.0_f64) {
            {
                let __m: String = [String::from("counter "), rt::num_to_string(chunk.entity(l_i)), String::from(" times "), rt::num_to_string(l_gain), String::from(" overflows u32")].concat();
                return Err(rt::Fault::throw(3, rt::Throw::RangeError, &__m));
            }
        }
        // if (s.value(i) !== v) s.setValue(i, v);
        if (f64::from(t1[l_i].value) != l_v) {
            t1[l_i].value = rt::to_uint32(l_v);
            chunk.mark(4, l_i)?;
        }
    }
    Ok(())
}

/// counter.ts `load/capability[counter_js.spawn]`
fn f2_spawn<'h>(cx: &mut rt::Call, hp: &'h rt::Heap, cap: &Cap2, args: Record4) -> Result<Record5<'h>, rt::Fault> {
    let l_count: f64 = (args).count;
    // if (!(count >= 1 && count <= 10000)) throw new Status("INVALID", "`count` must be 1 to 10000");
    if (!((l_count >= 1.0_f64) && (l_count <= 10000.0_f64))) {
        {
            let __m: String = [String::from("`count` must be 1 to 10000")].concat();
            return Err(rt::Fault::status(6, status::INVALID, __m));
        }
    }
    // const entities: Entity[] = [];
    let l_entities: &'h rt::JsArray<f64> = rt::JsArray::<f64>::new(hp, vec![]);
    // for (let i = 0; i < count; i++) {
    {
        let mut l_i: f64 = 0.0_f64;
        'l1: while (l_i < l_count) {
            'l2: {
                // entities.push(cx.commands.spawn([[Counter, { value: 0 }], [Scaled, { value: 0 }]]));
                let _ = (l_entities).push(7, cx.spawn(8, &[(cap.Counter, rt::bytes(&({ let mut __t1: Counter = rt::zeroed(); __t1.value = 0_u32; __t1 }))), (cap.Scaled, rt::bytes(&({ let mut __t2: Scaled = rt::zeroed(); __t2.value = 0_u32; __t2 })))])?)?;
            }
            l_i = (l_i + 1.0_f64);
        }
    }
    // return { entities };
    return Ok(Record5 { entities: l_entities });
}

/// counter.ts `load/capability[counter_js.gain.set]`
fn f3_set<'h>(cx: &mut rt::Call, hp: &'h rt::Heap, cap: &Cap3, args: Record6) -> Result<Record6, rt::Fault> {
    let l_gain: f64 = (args).gain;
    // cx.commands.insert(input, Gain, { value: gain });
    cx.insert(10, cap.input, cap.Gain, rt::bytes(&({ let mut __t1: Gain = Gain::defaults(); __t1.value = rt::to_uint32(l_gain); __t1 })))?;
    // return { gain };
    return Ok(Record6 { gain: l_gain });
}

/// counter.ts `load/capability[counter_js.gain.get]`
fn f4_get<'h>(cx: &mut rt::Call, hp: &'h rt::Heap, cap: &Cap4) -> Result<Record6, rt::Fault> {
    {
        return Ok(Record6 { gain: (match (cx.read::<Gain>(12, cap.input, cap.Gain)?).map(|__t2| f64::from(__t2.value)) { Some(__t1) => __t1, None => 1.0_f64 }) });
    }
}

fn run_chunk(system: u32, chunk: luna_abi::Chunk<'_>) -> Result<(), i32> {
    let mut cx = rt::Call::new(chunk.host);
    let hp = rt::Heap::new();
    let chunk = rt::Chunk::new(chunk);
    let r = match system {
        2147483648 => Cap0::read(&cx, 1).and_then(|cap| f0_run(&mut cx, &hp, &chunk, &cap)),
        2147483649 => Cap1::read(&cx, 5).and_then(|cap| f1_run(&mut cx, &hp, &chunk, &cap)),
        _ => return Err(status::NOT_FOUND),
    };
    rt::finish(&cx, r)
}

fn call(function: u32, host: Host, args: &[u8], out: &mut [u8]) -> Result<usize, i32> {
    if function == rt::Writer::PENDING {
        return rt::Writer::pending(out);
    }
    let mut cx = rt::Call::new(host);
    let hp = rt::Heap::new();
    let mut args = rt::Reader::new(args);
    let mut out = rt::Writer::new(out);
    match function {
        2147483650 => {
            let _ = args.id()?;
            let __p1 = Record4 { count: args.number()? };
            let r = Cap2::read(&cx, 9).and_then(|cap| f2_spawn(&mut cx, &hp, &cap, __p1));
            let v = rt::finish(&cx, r)?;
            { let __a = v.entities; out.id(__a.len() as u32)?; let mut __i = 0usize; while let Some(__x) = __a.at(__i) { __i += 1; out.number(__x)?; } }
        }
        2147483651 => {
            let _ = args.id()?;
            let __p1 = Record6 { gain: args.number()? };
            let r = Cap3::read(&cx, 11).and_then(|cap| f3_set(&mut cx, &hp, &cap, __p1));
            let v = rt::finish(&cx, r)?;
            out.number(v.gain)?;
        }
        2147483652 => {
            let _ = args.id()?;
            let r = Cap4::read(&cx, 13).and_then(|cap| f4_get(&mut cx, &hp, &cap));
            let v = rt::finish(&cx, r)?;
            out.number(v.gain)?;
        }
        _ => return Err(status::NOT_FOUND),
    }
    Ok(out.finish())
}
}

/// The functions `luna.script` links from this library.
pub const COMPILED: luna_abi::Compiled = luna_compiled::COMPILED;
