// The large-scale ECS systems in Haxe: `chunk(sys, n, c0, c1, c2)` runs system `sys` over `n`
// rows of raw POD columns. One source, two targets:
// - HashLink (HL/C natively): a column is an `hl.Bytes` (a raw pointer); host functions are
//   HashLink natives that the C glue provides.
// - JavaScript (the browser): a column is a byte address in the engine module's memory, read and
//   written in place through typed-array views; host functions are the engine's exports.
#if hl
typedef Ptr = hl.Bytes;
typedef F32 = Single;
#else
typedef Ptr = Int;
// JavaScript computes in doubles; the typed-array stores round to f32.
typedef F32 = Float;
#end

class M {
	#if hl
	public static inline function f(p:Ptr, i:Int):F32
		return p.getF32(i << 2);

	public static inline function sf(p:Ptr, i:Int, v:F32):Void
		p.setF32(i << 2, v);

	public static inline function u(p:Ptr, i:Int):Int
		return p.getI32(i << 2);

	public static inline function su(p:Ptr, i:Int, v:Int):Void
		p.setI32(i << 2, v);

	public static inline function isNull(p:Ptr):Bool
		return p == null;
	#else
	public static var F32:js.lib.Float32Array;
	public static var U32:js.lib.Uint32Array;

	public static inline function f(p:Ptr, i:Int):F32
		return F32[(p >> 2) + i];

	public static inline function sf(p:Ptr, i:Int, v:F32):Void
		F32[(p >> 2) + i] = v;

	public static inline function u(p:Ptr, i:Int):Int
		return U32[(p >> 2) + i];

	public static inline function su(p:Ptr, i:Int, v:Int):Void
		U32[(p >> 2) + i] = v;

	public static inline function isNull(p:Ptr):Bool
		return p == 0;
	#end
}

@:keep
#if js @:expose #end
class Systems {
	static inline var DT:F32 = 1.0 / 60.0;
	static inline var STEER_GAIN:F32 = 2.0;
	static inline var COHESION:F32 = 0.5;
	static inline var BOUND:F32 = 120.0;
	static inline var VIEW_R2:F32 = 3600.0;
	static inline var ANCHORS = 8;

	static var frame = 0;
	static var every = 100;
	static var anchors:Array<F32> = [for (_ in 0...3 * ANCHORS) 0.0];

	#if hl
	@:hlNative("lhost", "get") static function get(lo:Int, hi:Int):Ptr {
		return null;
	}

	@:hlNative("lhost", "send") static function send(lo:Int, hi:Int, amount:F32):Void {}

	@:hlNative("lhost", "add") static function add(a:Float, b:Float):Float {
		return 0;
	}
	#else
	static inline function get(lo:Int, hi:Int):Ptr
		return js.Syntax.code("luna_host_get({0}, {1})", lo, hi);

	static inline function send(lo:Int, hi:Int, amount:F32):Void
		js.Syntax.code("luna_host_send({0}, {1}, {2})", lo, hi, amount);

	static inline function add(a:Float, b:Float):Float
		return js.Syntax.code("luna_host_add({0}, {1})", a, b);

	/** Points the column views at the engine module's memory (again after it grows). */
	public static function setMemory(buffer:js.lib.ArrayBuffer):Void {
		M.F32 = new js.lib.Float32Array(buffer);
		M.U32 = new js.lib.Uint32Array(buffer);
	}
	#end

	public static function main() {}

	public static function setFrame(f:Int, e:Int):Void {
		frame = f;
		every = e;
	}

	public static function echo(x:Float):Float {
		return x + 1.0;
	}

	public static function calls(n:Int):Float {
		var acc = 0.0;
		for (_ in 0...n)
			acc = add(acc, 1.0);
		return acc;
	}

	public static function chunk(sys:Int, n:Int, c0:Ptr, c1:Ptr, c2:Ptr):Float {
		switch (sys) {
			case 0:
				integrate(n, c0, c1);
			case 1:
				steer(n, c0, c1, c2);
			case 2:
				flock(n, c0, c1);
			case 3:
				bounds(n, c0, c1);
			case 4:
				cull(n, c0, c1);
			case 5:
				regen(n, c0);
			case 6:
				cooldown(n, c0);
			case 7:
				return count(n, c0, c1);
			case 8:
				random(n, c0, c1);
			case 9:
				sendSys(n, c0, c1);
			case 10:
				return read(n, c1);
			default:
				return Math.NaN;
		}
		return 0.0;
	}

	static function integrate(n:Int, p:Ptr, v:Ptr) {
		for (i in 0...3 * n)
			M.sf(p, i, M.f(p, i) + M.f(v, i) * DT);
	}

	static function steer(n:Int, t:Ptr, p:Ptr, v:Ptr) {
		for (i in 0...n) {
			var o = get(M.u(t, 2 * i), M.u(t, 2 * i + 1));
			if (M.isNull(o))
				continue;
			var dx:F32 = M.f(o, 0) - M.f(p, 3 * i);
			var dy:F32 = M.f(o, 1) - M.f(p, 3 * i + 1);
			var dz:F32 = M.f(o, 2) - M.f(p, 3 * i + 2);
			var s:F32 = STEER_GAIN * DT / Math.sqrt(dx * dx + dy * dy + dz * dz + 1.0);
			M.sf(v, 3 * i, M.f(v, 3 * i) + dx * s);
			M.sf(v, 3 * i + 1, M.f(v, 3 * i + 1) + dy * s);
			M.sf(v, 3 * i + 2, M.f(v, 3 * i + 2) + dz * s);
		}
	}

	static function flock(n:Int, p:Ptr, v:Ptr) {
		var a = anchors;
		for (k in 0...ANCHORS) {
			var o = get(k, 1);
			a[3 * k] = M.f(o, 0);
			a[3 * k + 1] = M.f(o, 1);
			a[3 * k + 2] = M.f(o, 2);
		}
		var c:F32 = COHESION * DT;
		for (i in 0...n) {
			var x = M.f(p, 3 * i), y = M.f(p, 3 * i + 1), z = M.f(p, 3 * i + 2);
			var best:F32 = Math.POSITIVE_INFINITY;
			var bi = 0;
			for (k in 0...ANCHORS) {
				var dx:F32 = a[3 * k] - x;
				var dy:F32 = a[3 * k + 1] - y;
				var dz:F32 = a[3 * k + 2] - z;
				var d2:F32 = dx * dx + dy * dy + dz * dz;
				if (d2 < best) {
					best = d2;
					bi = k;
				}
			}
			M.sf(v, 3 * i, M.f(v, 3 * i) + (a[3 * bi] - x) * c);
			M.sf(v, 3 * i + 1, M.f(v, 3 * i + 1) + (a[3 * bi + 1] - y) * c);
			M.sf(v, 3 * i + 2, M.f(v, 3 * i + 2) + (a[3 * bi + 2] - z) * c);
		}
	}

	static function bounds(n:Int, p:Ptr, v:Ptr) {
		for (i in 0...3 * n) {
			var x = M.f(p, i);
			if (x > BOUND) {
				M.sf(p, i, BOUND);
				M.sf(v, i, -M.f(v, i));
			} else if (x < -BOUND) {
				M.sf(p, i, -BOUND);
				M.sf(v, i, -M.f(v, i));
			}
		}
	}

	static function cull(n:Int, p:Ptr, f:Ptr) {
		for (i in 0...n) {
			var x = M.f(p, 3 * i), y = M.f(p, 3 * i + 1), z = M.f(p, 3 * i + 2);
			M.su(f, 2 * i, x * x + y * y + z * z < VIEW_R2 ? 1 : 0);
		}
	}

	static function regen(n:Int, h:Ptr) {
		for (i in 0...n) {
			var hp:F32 = M.f(h, 3 * i) + M.f(h, 3 * i + 2) * DT;
			if (hp < 0)
				hp = 0;
			var max = M.f(h, 3 * i + 1);
			if (hp > max)
				hp = max;
			M.sf(h, 3 * i, hp);
		}
	}

	static function cooldown(n:Int, c:Ptr) {
		for (i in 0...n) {
			var t:F32 = M.f(c, 2 * i) - DT;
			if (t <= 0)
				t += M.f(c, 2 * i + 1);
			M.sf(c, 2 * i, t);
		}
	}

	static function count(n:Int, h:Ptr, f:Ptr):Float {
		var k = 0;
		for (i in 0...n) {
			if (M.u(f, 2 * i) != 0 && M.f(h, 3 * i) < 0.5 * M.f(h, 3 * i + 1))
				k++;
		}
		return k;
	}

	static function random(n:Int, t:Ptr, a:Ptr) {
		for (i in 0...n) {
			var o = get(M.u(t, 2 * i), M.u(t, 2 * i + 1));
			if (M.isNull(o))
				continue;
			M.sf(a, 3 * i, M.f(a, 3 * i) + M.f(o, 0));
			M.sf(a, 3 * i + 1, M.f(a, 3 * i + 1) + M.f(o, 1));
			M.sf(a, 3 * i + 2, M.f(a, 3 * i + 2) + M.f(o, 2));
		}
	}

	static function sendSys(n:Int, e:Ptr, h:Ptr) {
		for (i in 0...n) {
			var lo = M.u(e, 2 * i);
			if ((lo + frame) % every == 0)
				send(lo, M.u(e, 2 * i + 1), M.f(h, 3 * i));
		}
	}

	// Event records: entity (two u32s), amount (f32), padding.
	static function read(n:Int, r:Ptr):Float {
		var sum = 0.0;
		for (i in 0...n)
			sum += M.f(r, 4 * i + 2);
		return sum;
	}
}
