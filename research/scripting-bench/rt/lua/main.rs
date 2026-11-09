//! The Lua family through mlua: PUC Lua 5.4 and 5.5 and LuaJIT copy chunk columns into tables;
//! Luau copies them into `buffer`s. `LUAJIT_FFI=1` makes the LuaJIT build read the columns in
//! place through the FFI; `LUAU_JIT=0` turns Luau's native code generation off.

use bench_core::Runtime;
use mlua::{Function, Lua};

#[cfg(feature = "luau")]
const SCRIPT: &str = include_str!("../../scripts/bench.luau");
#[cfg(not(feature = "luau"))]
const SCRIPT: &str = include_str!("../../scripts/bench.lua");

struct LuaRt {
    _lua: Lua,
    integrate: Function,
    mandel: Function,
    host_loop: Function,
    cb: Function,
    gc: Function,
    #[cfg(feature = "luau")]
    cols: (mlua::Buffer, mlua::Buffer),
    #[cfg(not(feature = "luau"))]
    cols: (mlua::Table, mlua::Table),
    #[cfg(feature = "luajit")]
    ffi: Option<Function>,
    copy: bool,
}

fn bytes(v: &[f32]) -> &[u8] {
    // SAFETY: f32 has no padding or invalid bit patterns.
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
}

fn bytes_mut(v: &mut [f32]) -> &mut [u8] {
    // SAFETY: as above.
    unsafe { std::slice::from_raw_parts_mut(v.as_mut_ptr() as *mut u8, std::mem::size_of_val(v)) }
}

impl LuaRt {
    fn new() -> mlua::Result<LuaRt> {
        #[cfg(feature = "luajit")]
        // SAFETY: the FFI library is wanted here; the bench script is trusted.
        let lua = unsafe { Lua::unsafe_new() };
        #[cfg(not(feature = "luajit"))]
        let lua = Lua::new();
        // Optimization level 2 (inlining, loop unrolling), as for release builds.
        #[cfg(feature = "luau")]
        lua.set_compiler(mlua::chunk::Compiler::new().set_optimization_level(2));
        #[cfg(feature = "luau")]
        lua.enable_jit(std::env::var("LUAU_JIT").as_deref() != Ok("0"));
        let g = lua.globals();
        g.set(
            "host_add",
            lua.create_function(|_, (a, b): (i64, i64)| Ok(a + b))?,
        )?;
        // Sandbox mode makes the globals read-only, which turns on Luau's safe environment: only
        // then do library calls such as `buffer.readf32` compile to fast calls (about 10x).
        #[cfg(feature = "luau")]
        lua.sandbox(true)?;
        let g = lua.globals();
        lua.load(SCRIPT).set_name("bench").exec()?;
        let n = 3 * bench_core::CHUNK;
        #[cfg(feature = "luau")]
        let cols = (
            lua.create_buffer_with_capacity(4 * n)?,
            lua.create_buffer_with_capacity(4 * n)?,
        );
        #[cfg(not(feature = "luau"))]
        let cols = (
            lua.create_table_with_capacity(n, 0)?,
            lua.create_table_with_capacity(n, 0)?,
        );
        g.get::<Function>("set_cols")?
            .call::<()>((cols.0.clone(), cols.1.clone()))?;
        #[cfg(feature = "luajit")]
        let ffi = if std::env::var("LUAJIT_FFI").as_deref() == Ok("1") {
            lua.load(include_str!("../../scripts/ffi.lua")).exec()?;
            Some(g.get("integrate_ffi")?)
        } else {
            None
        };
        Ok(LuaRt {
            integrate: g.get("integrate")?,
            mandel: g.get("mandel")?,
            host_loop: g.get("host_loop")?,
            cb: g.get("cb")?,
            gc: g.get("gc_frame")?,
            cols,
            #[cfg(feature = "luajit")]
            ffi,
            copy: true,
            _lua: lua,
        })
    }

    fn name() -> String {
        if cfg!(feature = "luau") {
            if std::env::var("LUAU_JIT").as_deref() == Ok("0") {
                "luau-interp".into()
            } else {
                "luau-codegen".into()
            }
        } else if cfg!(feature = "luajit") {
            if std::env::var("LUAJIT_FFI").as_deref() == Ok("1") {
                "luajit-ffi".into()
            } else {
                "luajit-tables".into()
            }
        } else if cfg!(feature = "lua55") {
            "lua-5.5".into()
        } else {
            "lua-5.4".into()
        }
    }
}

impl Runtime for LuaRt {
    fn integrate(&mut self, pos: &mut [f32], vel: &[f32], n: usize, dt: f32) {
        #[cfg(feature = "luajit")]
        if let Some(f) = &self.ffi {
            let p = mlua::LightUserData(pos.as_mut_ptr() as *mut _);
            let v = mlua::LightUserData(vel.as_ptr() as *mut _);
            f.call::<()>((n, dt, p, v)).unwrap();
            return;
        }
        #[cfg(feature = "luau")]
        {
            if self.copy {
                self.cols.0.write_bytes(0, bytes(pos));
                self.cols.1.write_bytes(0, bytes(vel));
            }
            self.integrate.call::<()>((n, dt)).unwrap();
            if self.copy {
                use std::io::Read;
                let mut c = self.cols.0.clone().cursor();
                c.read_exact(bytes_mut(pos)).unwrap();
            }
        }
        #[cfg(not(feature = "luau"))]
        {
            let _ = (bytes, bytes_mut);
            let (p, v) = &self.cols;
            if self.copy {
                for i in 0..3 * n {
                    p.raw_seti(i + 1, pos[i] as f64).unwrap();
                    v.raw_seti(i + 1, vel[i] as f64).unwrap();
                }
            }
            self.integrate.call::<()>((n, dt)).unwrap();
            if self.copy {
                for (i, x) in pos.iter_mut().enumerate().take(3 * n) {
                    *x = p.raw_get::<f64>(i + 1).unwrap() as f32;
                }
            }
        }
    }

    fn mandel(&mut self, w: i32, h: i32, maxit: i32) -> i64 {
        self.mandel.call::<f64>((w, h, maxit)).unwrap() as i64
    }

    fn host_loop(&mut self, n: i32) -> i64 {
        self.host_loop.call::<f64>(n).unwrap() as i64
    }

    fn callbacks(&mut self, n: i32) -> i64 {
        let mut sum = 0i64;
        for i in 0..n {
            sum += self.cb.call::<f64>(i).unwrap() as i64;
        }
        sum
    }

    fn gc_frame(&mut self, frame: i32) -> f64 {
        self.gc.call::<f64>(frame).unwrap()
    }

    fn set_copy(&mut self, copy: bool) -> bool {
        #[cfg(feature = "luajit")]
        if self.ffi.is_some() {
            return false;
        }
        self.copy = copy;
        true
    }
}

fn main() {
    let (rt, ms) = bench_core::timed(LuaRt::new);
    let mut rt = rt.unwrap();
    bench_core::main_for(&LuaRt::name(), ms, &mut rt);
}
