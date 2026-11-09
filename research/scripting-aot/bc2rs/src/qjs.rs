//! Reading a live closure's bytecode and captured variables out of QuickJS-NG's private
//! structures. The offsets are those of the QuickJS-NG that rquickjs-sys 0.14.0 vendors
//! (3a50dc5), x86_64 and aarch64 (LP64, `JSValue` = 16 bytes without NaN boxing). They are a
//! private ABI: [`Function::read`] checks what it can (class id through the public API,
//! counts against each other) and refuses a closure that does not fit.

use std::ffi::CStr;

use rquickjs::qjs;

/// `JS_CLASS_BYTECODE_FUNCTION` in this QuickJS-NG.
const CLASS_BYTECODE_FUNCTION: u32 = 13;

// JSObject: u.func.function_bytecode, u.func.var_refs.
const OBJ_BYTECODE: usize = 48;
const OBJ_VAR_REFS: usize = 56;
// JSFunctionBytecode.
const FB_BUF: usize = 24;
const FB_LEN: usize = 32;
const FB_CLOSURE_VAR: usize = 48;
const FB_ARG_COUNT: usize = 56;
const FB_VAR_COUNT: usize = 58;
const FB_STACK_SIZE: usize = 62;
const FB_CLOSURE_VAR_COUNT: usize = 66;
const FB_CPOOL_COUNT: usize = 68;
const FB_CPOOL: usize = 80;
// JSVarRef.pvalue.
const VR_PVALUE: usize = 24;
// JSClosureVar: 8 bytes; flags in byte 0 (closure_type:3, is_lexical:1, is_const:1), var_name @4.
const CV_SIZE: usize = 8;

unsafe fn rd<T: Copy>(p: *const u8, off: usize) -> T {
    unsafe { (p.add(off) as *const T).read_unaligned() }
}

pub struct ClosureVar {
    pub name: String,
    pub is_const: bool,
    pub is_lexical: bool,
}

/// A bytecode function's code and what the translator needs around it.
pub struct Function {
    pub code: Vec<u8>,
    pub arg_count: usize,
    pub var_count: usize,
    pub stack_size: usize,
    pub closure_vars: Vec<ClosureVar>,
    pub cpool: Vec<qjs::JSValue>,
    /// The closure's `JSVarRef*` array.
    pub var_refs: *mut *mut u8,
}

/// The text of `atom`.
pub fn atom_name(ctx: *mut qjs::JSContext, atom: u32) -> String {
    unsafe {
        let mut len = 0;
        let p = qjs::JS_AtomToCStringLen(ctx, &mut len, atom);
        if p.is_null() {
            return format!("<atom {atom}>");
        }
        let s = CStr::from_ptr(p).to_string_lossy().into_owned();
        qjs::JS_FreeCString(ctx, p);
        s
    }
}

impl Function {
    /// The bytecode of closure `f`, or why it cannot be read.
    ///
    /// # Safety
    /// `f` must be a live value of `ctx`, used under the runtime's lock.
    pub unsafe fn read(ctx: *mut qjs::JSContext, f: qjs::JSValue) -> Result<Function, String> {
        unsafe {
            if f.tag != qjs::JS_TAG_OBJECT as i64 {
                return Err("not an object".into());
            }
            if qjs::JS_GetClassID(f) != CLASS_BYTECODE_FUNCTION {
                return Err("not a plain bytecode function (generators and async functions are not compiled)".into());
            }
            let obj = f.u.ptr as *const u8;
            let fb: *const u8 = rd(obj, OBJ_BYTECODE);
            let var_refs: *mut *mut u8 = rd(obj, OBJ_VAR_REFS);
            let buf: *const u8 = rd(fb, FB_BUF);
            let len: i32 = rd(fb, FB_LEN);
            let arg_count = rd::<u16>(fb, FB_ARG_COUNT) as usize;
            let var_count = rd::<u16>(fb, FB_VAR_COUNT) as usize;
            let stack_size = rd::<u16>(fb, FB_STACK_SIZE) as usize;
            let cv_count = rd::<u16>(fb, FB_CLOSURE_VAR_COUNT) as usize;
            let cpool_count: i32 = rd(fb, FB_CPOOL_COUNT);
            let cpool: *const qjs::JSValue = rd(fb, FB_CPOOL);
            let cvs: *const u8 = rd(fb, FB_CLOSURE_VAR);
            if !(1..1 << 20).contains(&len)
                || stack_size == 0
                || !(0..1 << 16).contains(&cpool_count)
                || buf.is_null()
            {
                return Err(format!(
                    "the function's layout does not fit this QuickJS-NG (len {len}, stack {stack_size})"
                ));
            }
            let closure_vars = (0..cv_count)
                .map(|k| {
                    let flags: u8 = rd(cvs, k * CV_SIZE);
                    let name: u32 = rd(cvs, k * CV_SIZE + 4);
                    ClosureVar {
                        name: atom_name(ctx, name),
                        is_lexical: flags & 8 != 0,
                        is_const: flags & 16 != 0,
                    }
                })
                .collect();
            Ok(Function {
                code: std::slice::from_raw_parts(buf, len as usize).to_vec(),
                arg_count,
                var_count,
                stack_size,
                closure_vars,
                cpool: (0..cpool_count as usize).map(|k| *cpool.add(k)).collect(),
                var_refs,
            })
        }
    }

    /// Where captured variable `k`'s value lives (`JSVarRef.pvalue`), open or closed.
    ///
    /// # Safety
    /// As [`Function::read`]; valid while the closure lives.
    pub unsafe fn slot(&self, k: usize) -> *mut qjs::JSValue {
        unsafe { rd(*self.var_refs.add(k), VR_PVALUE) }
    }
}
