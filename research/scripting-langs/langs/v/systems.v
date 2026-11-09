// The large-scale ECS systems in V behind the scripts' C ABI (see the host's `native` crate):
// `luna_chunk(sys, n, c0, c1, c2)` runs system `sys` over `n` rows of raw POD columns; host
// functions come in a table through `luna_init`.
module main

import math

const dt = f32(1.0 / 60.0)
const steer_gain = f32(2.0)
const cohesion = f32(0.5)
const bound = f32(120.0)
const view_r2 = f32(3600.0)
const anchors = 8

type GetFn = fn (u32, u32) &f32

type SendFn = fn (u32, u32, f32)

type AddFn = fn (f64, f64) f64

struct Host {
	get  GetFn
	send SendFn
	add  AddFn
}

struct State {
mut:
	host  &Host = unsafe { nil }
	frame u32
	every u32 = 100
}

__global st = State{}

@[export: 'luna_init']
pub fn luna_init(h &Host) {
	unsafe {
		st.host = h
	}
}

@[export: 'luna_set_frame']
pub fn luna_set_frame(f u32, e u32) {
	st.frame = f
	st.every = e
}

@[export: 'luna_echo']
pub fn luna_echo(x f64) f64 {
	return x + 1.0
}

@[export: 'luna_calls']
pub fn luna_calls(n u32) f64 {
	mut acc := 0.0
	add := st.host.add
	for _ in 0 .. n {
		acc = add(acc, 1.0)
	}
	return acc
}

@[direct_array_access; inline]
fn integrate(n int, p &f32, v &f32) {
	unsafe {
		for i in 0 .. 3 * n {
			p[i] += v[i] * dt
		}
	}
}

@[direct_array_access]
fn steer(n int, t &u32, p &f32, v &f32) {
	get := st.host.get
	unsafe {
		for i in 0 .. n {
			o := get(t[2 * i], t[2 * i + 1])
			if isnil(o) {
				continue
			}
			dx := o[0] - p[3 * i]
			dy := o[1] - p[3 * i + 1]
			dz := o[2] - p[3 * i + 2]
			s := steer_gain * dt / math.sqrtf(dx * dx + dy * dy + dz * dz + f32(1.0))
			v[3 * i] += dx * s
			v[3 * i + 1] += dy * s
			v[3 * i + 2] += dz * s
		}
	}
}

@[direct_array_access]
fn flock(n int, p &f32, v &f32) {
	get := st.host.get
	mut a := [24]f32{}
	unsafe {
		for k in 0 .. anchors {
			o := get(u32(k), 1)
			a[3 * k] = o[0]
			a[3 * k + 1] = o[1]
			a[3 * k + 2] = o[2]
		}
		c := cohesion * dt
		for i in 0 .. n {
			x := p[3 * i]
			y := p[3 * i + 1]
			z := p[3 * i + 2]
			mut best := f32(math.inf(1))
			mut bi := 0
			for k in 0 .. anchors {
				dx := a[3 * k] - x
				dy := a[3 * k + 1] - y
				dz := a[3 * k + 2] - z
				d2 := dx * dx + dy * dy + dz * dz
				if d2 < best {
					best = d2
					bi = k
				}
			}
			v[3 * i] += (a[3 * bi] - x) * c
			v[3 * i + 1] += (a[3 * bi + 1] - y) * c
			v[3 * i + 2] += (a[3 * bi + 2] - z) * c
		}
	}
}

@[direct_array_access]
fn bounds(n int, p &f32, v &f32) {
	unsafe {
		for i in 0 .. 3 * n {
			if p[i] > bound {
				p[i] = bound
				v[i] = -v[i]
			} else if p[i] < -bound {
				p[i] = -bound
				v[i] = -v[i]
			}
		}
	}
}

@[direct_array_access]
fn cull(n int, p &f32, f &u32) {
	unsafe {
		for i in 0 .. n {
			x := p[3 * i]
			y := p[3 * i + 1]
			z := p[3 * i + 2]
			f[2 * i] = if x * x + y * y + z * z < view_r2 { u32(1) } else { u32(0) }
		}
	}
}

@[direct_array_access]
fn regen(n int, h &f32) {
	unsafe {
		for i in 0 .. n {
			mut hp := h[3 * i] + h[3 * i + 2] * dt
			if hp < 0 {
				hp = 0
			}
			if hp > h[3 * i + 1] {
				hp = h[3 * i + 1]
			}
			h[3 * i] = hp
		}
	}
}

@[direct_array_access]
fn cooldown(n int, c &f32) {
	unsafe {
		for i in 0 .. n {
			mut t := c[2 * i] - dt
			if t <= 0 {
				t += c[2 * i + 1]
			}
			c[2 * i] = t
		}
	}
}

@[direct_array_access]
fn count(n int, h &f32, f &u32) f64 {
	mut k := 0
	unsafe {
		for i in 0 .. n {
			if f[2 * i] != 0 && h[3 * i] < f32(0.5) * h[3 * i + 1] {
				k++
			}
		}
	}
	return f64(k)
}

@[direct_array_access]
fn random(n int, t &u32, a &f32) {
	get := st.host.get
	unsafe {
		for i in 0 .. n {
			o := get(t[2 * i], t[2 * i + 1])
			if isnil(o) {
				continue
			}
			a[3 * i] += o[0]
			a[3 * i + 1] += o[1]
			a[3 * i + 2] += o[2]
		}
	}
}

@[direct_array_access]
fn send(n int, e &u32, h &f32) {
	send_fn := st.host.send
	frame := st.frame
	every := st.every
	unsafe {
		for i in 0 .. n {
			lo := e[2 * i]
			if (lo + frame) % every == 0 {
				send_fn(lo, e[2 * i + 1], h[3 * i])
			}
		}
	}
}

// Event records: entity (two u32s), amount (f32), padding.
@[direct_array_access]
fn read(n int, r &f32) f64 {
	mut sum := 0.0
	unsafe {
		for i in 0 .. n {
			sum += f64(r[4 * i + 2])
		}
	}
	return sum
}

@[export: 'luna_chunk']
pub fn luna_chunk(sys u32, n u32, c0 voidptr, c1 voidptr, c2 voidptr) f64 {
	m := int(n)
	unsafe {
	match sys {
		0 { integrate(m, &f32(c0), &f32(c1)) }
		1 { steer(m, &u32(c0), &f32(c1), &f32(c2)) }
		2 { flock(m, &f32(c0), &f32(c1)) }
		3 { bounds(m, &f32(c0), &f32(c1)) }
		4 { cull(m, &f32(c0), &u32(c1)) }
		5 { regen(m, &f32(c0)) }
		6 { cooldown(m, &f32(c0)) }
		7 { return count(m, &f32(c0), &u32(c1)) }
		8 { random(m, &u32(c0), &f32(c1)) }
		9 { send(m, &u32(c0), &f32(c1)) }
		10 { return read(m, &f32(c1)) }
		else { return math.nan() }
	}
	}
	return 0.0
}
