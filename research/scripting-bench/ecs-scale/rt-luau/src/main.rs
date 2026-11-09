//! The systems in Luau (mlua, sandbox mode, `-O2`). Luau cannot view host memory, so each
//! chunk's term columns are copied into `buffer`s and the written ones copied back.
//! `LUAU_JIT=0` turns native code generation off (the interpreter).

use std::io::Read;

use ecs_host::{Col, Mode, Script};
use mlua::{Buffer, Function, Lua};

const SRC: &str = include_str!("../../scripts/systems.luau");

struct Luau {
    lua: Lua,
    run: Function,
    set_frame: Function,
    /// One buffer per term slot, grown to the largest chunk seen.
    bufs: Vec<Buffer>,
}

impl Luau {
    fn new(jit: bool) -> mlua::Result<Luau> {
        let lua = Lua::new();
        lua.set_compiler(mlua::chunk::Compiler::new().set_optimization_level(2));
        lua.enable_jit(jit);
        let g = lua.globals();
        g.set(
            "host_get",
            lua.create_function(|_, (lo, hi): (u32, u32)| {
                // SAFETY: `p` points at a Pos (3 floats) during the system run.
                Ok(match ecs_host::host_get(lo, hi) {
                    Some(p) => unsafe { (Some(*p), Some(*p.add(1)), Some(*p.add(2))) },
                    None => (None, None, None),
                })
            })?,
        )?;
        g.set(
            "host_send",
            lua.create_function(|_, (lo, hi, a): (u32, u32, f32)| {
                ecs_host::host_send(lo, hi, a);
                Ok(())
            })?,
        )?;
        g.set(
            "host_despawn",
            lua.create_function(|_, (lo, hi): (u32, u32)| {
                ecs_host::host_despawn(lo, hi);
                Ok(())
            })?,
        )?;
        g.set(
            "host_spawn",
            lua.create_function(|_, f: (f32, f32, f32, f32, f32, f32)| {
                ecs_host::host_spawn([f.0, f.1, f.2], [f.3, f.4, f.5]);
                Ok(())
            })?,
        )?;
        // Read-only globals turn on Luau's safe environment, which compiles `buffer.*` calls
        // to fast calls.
        lua.sandbox(true)?;
        let g = lua.globals();
        lua.load(SRC).set_name("systems").exec()?;
        let bufs = (0..3)
            .map(|_| lua.create_buffer_with_capacity(0))
            .collect::<mlua::Result<_>>()?;
        Ok(Luau {
            run: g.get("run")?,
            set_frame: g.get("set_frame")?,
            bufs,
            lua,
        })
    }
}

impl Script for Luau {
    fn set_frame(&mut self, frame: u32, every: u32) {
        self.set_frame.call::<()>((frame, every)).unwrap();
    }

    fn chunk(&mut self, sys: u32, n: usize, cols: &[Col]) -> f64 {
        for (k, c) in cols.iter().enumerate() {
            if self.bufs[k].len() < c.bytes {
                self.bufs[k] = self
                    .lua
                    .create_buffer_with_capacity(c.bytes.next_power_of_two())
                    .unwrap();
            }
            // SAFETY: the column holds `bytes` bytes during the call.
            self.bufs[k].write_bytes(0, unsafe { std::slice::from_raw_parts(c.ptr, c.bytes) });
        }
        let b = &self.bufs;
        let r = match cols.len() {
            1 => self.run.call::<f64>((sys, n, b[0].clone())),
            2 => self.run.call::<f64>((sys, n, b[0].clone(), b[1].clone())),
            _ => self
                .run
                .call::<f64>((sys, n, b[0].clone(), b[1].clone(), b[2].clone())),
        }
        .unwrap();
        for (k, c) in cols.iter().enumerate().filter(|(_, c)| c.write) {
            // SAFETY: as above; the system writes this column.
            let dst = unsafe { std::slice::from_raw_parts_mut(c.ptr, c.bytes) };
            self.bufs[k].clone().cursor().read_exact(dst).unwrap();
        }
        r
    }
}

fn main() {
    let jit = std::env::var("LUAU_JIT").as_deref() != Ok("0");
    let rt = Box::leak(Box::new(Luau::new(jit).unwrap()));
    ecs_host::main_for(
        if jit { "luau-codegen" } else { "luau-interp" },
        Mode::Script(rt),
    );
}
