# The large-scale ECS systems in Nim behind the scripts' C ABI (see the host's `native` crate):
# `luna_chunk(sys, n, c0, c1, c2)` runs system `sys` over `n` rows of raw POD columns; host
# functions come in a table through `luna_init` (natively) or as `env` imports (wasm32).

import std/math

type
  F = ptr UncheckedArray[float32]
  U = ptr UncheckedArray[uint32]
  Host {.bycopy.} = object
    get: proc (lo, hi: uint32): F {.cdecl.}
    send: proc (lo, hi: uint32, amount: float32) {.cdecl.}
    add: proc (a, b: float64): float64 {.cdecl.}

const
  DT = float32(1.0 / 60.0)
  SteerGain = 2'f32
  Cohesion = 0.5'f32
  Bound = 120'f32
  ViewR2 = 3600'f32
  Anchors = 8

var
  host: ptr Host
  frame: uint32
  every: uint32 = 100

when defined(lunaWasm):
  proc hostGet(lo, hi: uint32): F {.importc: "luna_host_get", cdecl.}
  proc hostSend(lo, hi: uint32, amount: float32) {.importc: "luna_host_send", cdecl.}
  proc hostAdd(a, b: float64): float64 {.importc: "luna_host_add", cdecl.}
else:
  template hostGet(lo, hi: uint32): F = host.get(lo, hi)
  template hostSend(lo, hi: uint32, amount: float32) = host.send(lo, hi, amount)
  template hostAdd(a, b: float64): float64 = host.add(a, b)

proc NimMain() {.importc, cdecl.}

proc luna_init(h: ptr Host) {.exportc, dynlib, cdecl.} =
  NimMain()
  host = h

proc luna_set_frame(f, e: uint32) {.exportc, dynlib, cdecl.} =
  frame = f
  every = e

proc luna_echo(x: float64): float64 {.exportc, dynlib, cdecl.} = x + 1.0

proc luna_calls(n: uint32): float64 {.exportc, dynlib, cdecl.} =
  var acc = 0.0
  for _ in 0'u32 ..< n:
    acc = hostAdd(acc, 1.0)
  acc

proc integrate(n: int, p, v: F) =
  for i in 0 ..< 3 * n:
    p[i] += v[i] * DT

proc steer(n: int, t: U, p, v: F) =
  for i in 0 ..< n:
    let o = hostGet(t[2 * i], t[2 * i + 1])
    if o == nil: continue
    let dx = o[0] - p[3 * i]
    let dy = o[1] - p[3 * i + 1]
    let dz = o[2] - p[3 * i + 2]
    let s = SteerGain * DT / sqrt(dx * dx + dy * dy + dz * dz + 1'f32)
    v[3 * i] += dx * s
    v[3 * i + 1] += dy * s
    v[3 * i + 2] += dz * s

proc flock(n: int, p, v: F) =
  var a: array[3 * Anchors, float32]
  for k in 0 ..< Anchors:
    let o = hostGet(uint32(k), 1)
    a[3 * k] = o[0]
    a[3 * k + 1] = o[1]
    a[3 * k + 2] = o[2]
  let c = Cohesion * DT
  for i in 0 ..< n:
    let x = p[3 * i]
    let y = p[3 * i + 1]
    let z = p[3 * i + 2]
    var best = Inf.float32
    var bi = 0
    for k in 0 ..< Anchors:
      let dx = a[3 * k] - x
      let dy = a[3 * k + 1] - y
      let dz = a[3 * k + 2] - z
      let d2 = dx * dx + dy * dy + dz * dz
      if d2 < best:
        best = d2
        bi = k
    v[3 * i] += (a[3 * bi] - x) * c
    v[3 * i + 1] += (a[3 * bi + 1] - y) * c
    v[3 * i + 2] += (a[3 * bi + 2] - z) * c

proc bounds(n: int, p, v: F) =
  for i in 0 ..< 3 * n:
    if p[i] > Bound:
      p[i] = Bound
      v[i] = -v[i]
    elif p[i] < -Bound:
      p[i] = -Bound
      v[i] = -v[i]

proc cull(n: int, p: F, f: U) =
  for i in 0 ..< n:
    let x = p[3 * i]
    let y = p[3 * i + 1]
    let z = p[3 * i + 2]
    f[2 * i] = if x * x + y * y + z * z < ViewR2: 1'u32 else: 0'u32

proc regen(n: int, h: F) =
  for i in 0 ..< n:
    let hp = h[3 * i] + h[3 * i + 2] * DT
    h[3 * i] = min(max(hp, 0'f32), h[3 * i + 1])

proc cooldown(n: int, c: F) =
  for i in 0 ..< n:
    var t = c[2 * i] - DT
    if t <= 0'f32: t += c[2 * i + 1]
    c[2 * i] = t

proc count(n: int, h: F, f: U): float64 =
  var k = 0
  for i in 0 ..< n:
    if f[2 * i] != 0 and h[3 * i] < 0.5'f32 * h[3 * i + 1]: inc k
  float64(k)

proc random(n: int, t: U, a: F) =
  for i in 0 ..< n:
    let o = hostGet(t[2 * i], t[2 * i + 1])
    if o == nil: continue
    a[3 * i] += o[0]
    a[3 * i + 1] += o[1]
    a[3 * i + 2] += o[2]

proc send(n: int, e: U, h: F) =
  for i in 0 ..< n:
    let lo = e[2 * i]
    if (lo + frame) mod every == 0:
      hostSend(lo, e[2 * i + 1], h[3 * i])

# Event records: entity (two u32s), amount (f32), padding.
proc read(n: int, r: F): float64 =
  var sum = 0.0
  for i in 0 ..< n:
    sum += float64(r[4 * i + 2])
  sum

proc luna_chunk(sys, n: uint32, c0, c1, c2: pointer): float64 {.exportc, dynlib, cdecl.} =
  let n = int(n)
  case sys
  of 0: integrate(n, cast[F](c0), cast[F](c1))
  of 1: steer(n, cast[U](c0), cast[F](c1), cast[F](c2))
  of 2: flock(n, cast[F](c0), cast[F](c1))
  of 3: bounds(n, cast[F](c0), cast[F](c1))
  of 4: cull(n, cast[F](c0), cast[U](c1))
  of 5: regen(n, cast[F](c0))
  of 6: cooldown(n, cast[F](c0))
  of 7: return count(n, cast[F](c0), cast[U](c1))
  of 8: random(n, cast[U](c0), cast[F](c1))
  of 9: send(n, cast[U](c0), cast[F](c1))
  of 10: return read(n, cast[F](c1))
  else: return NaN
  0.0
