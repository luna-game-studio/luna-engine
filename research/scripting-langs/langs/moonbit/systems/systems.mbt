// The large-scale ECS systems in MoonBit behind the scripts' C ABI: `luna_chunk(sys, n, c0, c1,
// c2)` runs system `sys` over `n` rows of raw POD columns. Column access and host calls go
// through the per-backend primitives in `native.mbt` (C stubs) and `wasm.mbt` (inline wasm and
// imports): `getf`, `setf`, `getu`, `setu`, `is_null`, `host_get`, `host_send`, `host_add`.

let dt : Float = 1.0 / 60.0

let steer_gain : Float = 2.0

let cohesion : Float = 0.5

let bound : Float = 120.0

let view_r2 : Float = 3600.0

priv struct State {
  mut frame : UInt
  mut every : UInt
}

let st : State = { frame: 0, every: 100 }

let anchors : FixedArray[Float] = FixedArray::make(24, 0.0)

#export_name("luna_set_frame")
pub fn luna_set_frame(f : UInt, e : UInt) -> Unit {
  st.frame = f
  st.every = e
}

#export_name("luna_echo")
pub fn luna_echo(x : Double) -> Double {
  x + 1.0
}

#export_name("luna_calls")
pub fn luna_calls(n : UInt) -> Double {
  let mut acc = 0.0
  for _ in 0U..<n {
    acc = host_add(acc, 1.0)
  }
  acc
}

fn integrate(n : Int, p : P, v : P) -> Unit {
  for i in 0..<(3 * n) {
    setf(p, i, getf(p, i) + getf(v, i) * dt)
  }
}

fn steer(n : Int, t : P, p : P, v : P) -> Unit {
  for i in 0..<n {
    let o = host_get(getu(t, 2 * i), getu(t, 2 * i + 1))
    if is_null(o) {
      continue
    }
    let dx = getf(o, 0) - getf(p, 3 * i)
    let dy = getf(o, 1) - getf(p, 3 * i + 1)
    let dz = getf(o, 2) - getf(p, 3 * i + 2)
    let s = steer_gain * dt / (dx * dx + dy * dy + dz * dz + 1.0).sqrt()
    setf(v, 3 * i, getf(v, 3 * i) + dx * s)
    setf(v, 3 * i + 1, getf(v, 3 * i + 1) + dy * s)
    setf(v, 3 * i + 2, getf(v, 3 * i + 2) + dz * s)
  }
}

fn flock(n : Int, p : P, v : P) -> Unit {
  let a = anchors
  for k in 0..<8 {
    let o = host_get(k.reinterpret_as_uint(), 1)
    a[3 * k] = getf(o, 0)
    a[3 * k + 1] = getf(o, 1)
    a[3 * k + 2] = getf(o, 2)
  }
  let c = cohesion * dt
  for i in 0..<n {
    let x = getf(p, 3 * i)
    let y = getf(p, 3 * i + 1)
    let z = getf(p, 3 * i + 2)
    let mut best : Float = 1.0e30
    let mut bi = 0
    for k in 0..<8 {
      let dx = a[3 * k] - x
      let dy = a[3 * k + 1] - y
      let dz = a[3 * k + 2] - z
      let d2 = dx * dx + dy * dy + dz * dz
      if d2 < best {
        best = d2
        bi = k
      }
    }
    setf(v, 3 * i, getf(v, 3 * i) + (a[3 * bi] - x) * c)
    setf(v, 3 * i + 1, getf(v, 3 * i + 1) + (a[3 * bi + 1] - y) * c)
    setf(v, 3 * i + 2, getf(v, 3 * i + 2) + (a[3 * bi + 2] - z) * c)
  }
}

fn bounds(n : Int, p : P, v : P) -> Unit {
  for i in 0..<(3 * n) {
    let x = getf(p, i)
    if x > bound {
      setf(p, i, bound)
      setf(v, i, -getf(v, i))
    } else if x < -bound {
      setf(p, i, -bound)
      setf(v, i, -getf(v, i))
    }
  }
}

fn cull(n : Int, p : P, f : P) -> Unit {
  for i in 0..<n {
    let x = getf(p, 3 * i)
    let y = getf(p, 3 * i + 1)
    let z = getf(p, 3 * i + 2)
    setu(f, 2 * i, if x * x + y * y + z * z < view_r2 { 1 } else { 0 })
  }
}

fn regen(n : Int, h : P) -> Unit {
  for i in 0..<n {
    let mut hp = getf(h, 3 * i) + getf(h, 3 * i + 2) * dt
    if hp < 0.0 {
      hp = 0.0
    }
    let max = getf(h, 3 * i + 1)
    if hp > max {
      hp = max
    }
    setf(h, 3 * i, hp)
  }
}

fn cooldown(n : Int, c : P) -> Unit {
  for i in 0..<n {
    let mut t = getf(c, 2 * i) - dt
    if t <= 0.0 {
      t = t + getf(c, 2 * i + 1)
    }
    setf(c, 2 * i, t)
  }
}

fn count(n : Int, h : P, f : P) -> Double {
  let mut k = 0
  for i in 0..<n {
    if getu(f, 2 * i) != 0 && getf(h, 3 * i) < 0.5 * getf(h, 3 * i + 1) {
      k = k + 1
    }
  }
  k.to_double()
}

fn random(n : Int, t : P, a : P) -> Unit {
  for i in 0..<n {
    let o = host_get(getu(t, 2 * i), getu(t, 2 * i + 1))
    if is_null(o) {
      continue
    }
    setf(a, 3 * i, getf(a, 3 * i) + getf(o, 0))
    setf(a, 3 * i + 1, getf(a, 3 * i + 1) + getf(o, 1))
    setf(a, 3 * i + 2, getf(a, 3 * i + 2) + getf(o, 2))
  }
}

fn send(n : Int, e : P, h : P) -> Unit {
  let frame = st.frame
  let every = st.every
  for i in 0..<n {
    let lo = getu(e, 2 * i)
    if (lo + frame) % every == 0 {
      host_send(lo, getu(e, 2 * i + 1), getf(h, 3 * i))
    }
  }
}

// Event records: entity (two u32s), amount (f32), padding.
fn read(n : Int, r : P) -> Double {
  let mut sum = 0.0
  for i in 0..<n {
    sum = sum + getf(r, 4 * i + 2).to_double()
  }
  sum
}

#export_name("luna_chunk")
pub fn luna_chunk(sys : UInt, n : UInt, c0 : P, c1 : P, c2 : P) -> Double {
  let n = n.reinterpret_as_int()
  match sys.reinterpret_as_int() {
    0 => integrate(n, c0, c1)
    1 => steer(n, c0, c1, c2)
    2 => flock(n, c0, c1)
    3 => bounds(n, c0, c1)
    4 => cull(n, c0, c1)
    5 => regen(n, c0)
    6 => cooldown(n, c0)
    7 => return count(n, c0, c1)
    8 => random(n, c0, c1)
    9 => send(n, c0, c1)
    10 => return read(n, c1)
    _ => return 0.0 / 0.0
  }
  0.0
}
