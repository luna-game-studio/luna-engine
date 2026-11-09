// Wasm primitives: a column is an address in linear memory, read and written by inline wasm;
// host functions are imports from `env`.

type P = Int

extern "wasm" fn getf(p : Int, i : Int) -> Float =
  #|(func (param i32 i32) (result f32)
  #|  (f32.load (i32.add (local.get 0) (i32.shl (local.get 1) (i32.const 2)))))

extern "wasm" fn setf(p : Int, i : Int, v : Float) -> Unit =
  #|(func (param i32 i32 f32)
  #|  (f32.store (i32.add (local.get 0) (i32.shl (local.get 1) (i32.const 2))) (local.get 2)))

extern "wasm" fn getu(p : Int, i : Int) -> UInt =
  #|(func (param i32 i32) (result i32)
  #|  (i32.load (i32.add (local.get 0) (i32.shl (local.get 1) (i32.const 2)))))

extern "wasm" fn setu(p : Int, i : Int, v : UInt) -> Unit =
  #|(func (param i32 i32 i32)
  #|  (i32.store (i32.add (local.get 0) (i32.shl (local.get 1) (i32.const 2))) (local.get 2)))

fn is_null(p : Int) -> Bool {
  p == 0
}

fn host_get(lo : UInt, hi : UInt) -> Int = "env" "luna_host_get"

fn host_send(lo : UInt, hi : UInt, amount : Float) -> Unit = "env" "luna_host_send"

fn host_add(a : Double, b : Double) -> Double = "env" "luna_host_add"
