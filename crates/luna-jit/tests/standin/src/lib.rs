//! The engine module's stand-in for the WebAssembly lowering's tests: a wasm32 module with the
//! runtime functions generated code imports and the library that enters it, over a recording
//! host. A run arrives as JSON in this module's memory and its result leaves the same way;
//! `run.mjs` is the page's side.

#[path = "../../common/world.rs"]
mod world;

use luna_app::{host_table, with_handle};
use luna_jit::flat::Entry;
use serde_json::{Value, json};
use world::World;

/// `len` bytes for a request.
#[unsafe(no_mangle)]
pub extern "C" fn standin_alloc(len: u32) -> *mut u8 {
    Box::leak(vec![0u8; len as usize].into_boxed_slice()).as_mut_ptr()
}

/// The table index of runtime function `k`.
#[unsafe(no_mangle)]
pub extern "C" fn standin_rt(k: u32) -> u32 {
    (luna_jit::rt::RT[k as usize].addr)() as u32
}

/// Types the module whose only file is the `len` bytes of text at `source`, lowers its typed
/// functions and writes their WebAssembly, as a load does in the engine module: how many
/// functions were typed, `u32::MAX` when the module is refused before typing.
///
/// # Safety
/// `source` holds `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn standin_lower(source: *const u8, len: u32) -> u32 {
    // SAFETY: the caller's.
    let source = unsafe { std::slice::from_raw_parts(source, len as usize) };
    let module = luna_tsc::Module {
        name: "t.standin".into(),
        files: vec![(
            "main.js".into(),
            String::from_utf8_lossy(source).into_owned(),
        )],
        contracts: Vec::new(),
        provides: Vec::new(),
    };
    let Ok(typed) = luna_tsc::typed(&module, 0) else {
        return u32::MAX;
    };
    let lowered = luna_jit::lower::lower(&typed, 0, luna_jit::flat::T::I32).expect("lowered");
    assert!(!luna_jit::wasm::module(&lowered, false).is_empty());
    typed.functions.len() as u32
}

fn bytes(v: &Value) -> Vec<u8> {
    let all = v.as_array().into_iter().flatten();
    all.map(|b| b.as_u64().unwrap_or(0) as u8).collect()
}

/// Runs the request at `request` (`{link: {ids, base, entries, texts}, run: {id, system, rows,
/// columns, args, captures, components, cells, events}}`): a pointer to the length of the
/// answer's JSON (`{status, columns, out, log, failed, cells}`) and the JSON after it. A cell
/// crosses as its bits, so a NaN keeps them.
///
/// # Safety
/// `request` holds `len` bytes, and the table holds the linked module's functions from
/// `link.base` up.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn standin_run(request: *const u8, len: u32) -> *const u8 {
    // SAFETY: the caller's.
    let request = unsafe { std::slice::from_raw_parts(request, len as usize) };
    let request: Value = serde_json::from_slice(request).expect("a request");
    let (link, run) = (&request["link"], &request["run"]);
    let number = |v: &Value| v.as_u64().unwrap_or(0) as u32;
    let entry = |e: &Value| Entry {
        func: e[0].as_u64().map(|f| f as usize),
        system: e[1] == true,
        args: number(&e[2]),
        out: number(&e[3]),
        dynamic: e[7] == true,
        frame: number(&e[4]),
        captures: number(&e[5]),
        site: number(&e[6]),
    };
    let entries = link["entries"].as_array().expect("entries");
    let texts = link["texts"].as_array().expect("texts").iter();
    let texts = texts.map(|t| t.as_str().unwrap_or_default().to_string());
    let (ids, base) = (number(&link["ids"]), number(&link["base"]));
    // SAFETY: the caller's.
    let library = unsafe {
        luna_jit::Library::installed(
            entries.iter().map(entry).collect(),
            texts.collect(),
            ids,
            base,
        )
    };
    let numbers = |v: &Value| -> Vec<f64> {
        let all = v.as_array().into_iter().flatten();
        all.map(|x| x.as_f64().unwrap_or(f64::NAN)).collect()
    };
    let mut world = World {
        captures: bytes(&run["captures"]),
        cells: numbers(&run["cells"]),
        ..World::default()
    };
    for e in run["events"].as_array().into_iter().flatten() {
        let n = |k: usize| e[k].as_u64().unwrap_or(0);
        world.events.push((n(0), n(1), e[2] == true, bytes(&e[3])));
    }
    for c in run["components"].as_array().into_iter().flatten() {
        let key = (c[0].as_u64().unwrap_or(0), number(&c[1]));
        world.components.insert(key, bytes(&c[2]));
    }
    let id = number(&run["id"]);
    let rows = number(&run["rows"]) as usize;
    let mut columns: Vec<Vec<u8>> = run["columns"]
        .as_array()
        .into_iter()
        .flatten()
        .map(bytes)
        .collect();
    let mut out = vec![0u8; 256];
    let status = with_handle(&mut world, |h| {
        if run["system"] == true {
            // Generation 1, so an entity's number is past 2^32.
            let entities: Vec<u64> = (1..=rows as u64).map(|k| 1 << 32 | k).collect();
            let pointers: Vec<*mut u8> = columns.iter_mut().map(|c| c.as_mut_ptr()).collect();
            // SAFETY: `h` is the handle of `world`'s call; the columns hold `rows` rows.
            unsafe {
                library.run_chunk(
                    host_table(),
                    id,
                    h,
                    rows,
                    entities.as_ptr(),
                    pointers.as_ptr(),
                )
            }
        } else {
            // SAFETY: `h` is the handle of `world`'s call.
            unsafe { library.call(host_table(), id, h, &bytes(&run["args"]), &mut out) }
        }
    });
    out.truncate(status.max(0) as usize);
    let answer = json!({
        "status": status, "columns": columns, "out": out, "log": world.log,
        "failed": world.failed.map(|(s, site, why)| json!([s, site, why])),
        "cells": world.cells.iter().map(|c| c.to_bits().to_string()).collect::<Vec<_>>(),
    });
    let answer = answer.to_string();
    let mut reply = (answer.len() as u32).to_le_bytes().to_vec();
    reply.extend(answer.bytes());
    Box::leak(reply.into_boxed_slice()).as_ptr()
}
