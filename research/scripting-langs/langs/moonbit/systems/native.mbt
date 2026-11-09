// Native primitives: a column is a C pointer; every access is a small C function in `stub.c`.

#external
type P

extern "C" fn getf(p : P, i : Int) -> Float = "lm_getf"

extern "C" fn setf(p : P, i : Int, v : Float) -> Unit = "lm_setf"

extern "C" fn getu(p : P, i : Int) -> UInt = "lm_getu"

extern "C" fn setu(p : P, i : Int, v : UInt) -> Unit = "lm_setu"

extern "C" fn is_null(p : P) -> Bool = "lm_is_null"

extern "C" fn host_get(lo : UInt, hi : UInt) -> P = "lm_get"

extern "C" fn host_send(lo : UInt, hi : UInt, amount : Float) -> Unit = "lm_send"

extern "C" fn host_add(a : Double, b : Double) -> Double = "lm_add"
