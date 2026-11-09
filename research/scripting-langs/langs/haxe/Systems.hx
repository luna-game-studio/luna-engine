// The large-scale ECS systems in Haxe for HashLink (HL/C natively): `chunk(sys, n, c0, c1, c2)`
// runs system `sys` over `n` rows of raw POD columns, read and written through `hl.Bytes` (a raw
// pointer in HashLink). Host functions are HashLink natives that the C glue provides.
import hl.Bytes;

@:keep
class Systems {
	static inline var DT:Single = 1.0 / 60.0;
	static inline var STEER_GAIN:Single = 2.0;
	static inline var COHESION:Single = 0.5;
	static inline var BOUND:Single = 120.0;
	static inline var VIEW_R2:Single = 3600.0;
	static inline var ANCHORS = 8;

	static var frame = 0;
	static var every = 100;
	static var anchors:Bytes;

	@:hlNative("lhost", "get") static function get(lo:Int, hi:Int):Bytes {
		return null;
	}

	@:hlNative("lhost", "send") static function send(lo:Int, hi:Int, amount:Single):Void {}

	@:hlNative("lhost", "add") static function add(a:Float, b:Float):Float {
		return 0;
	}

	public static function main() {
		anchors = new Bytes(4 * 3 * ANCHORS);
	}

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

	public static function chunk(sys:Int, n:Int, c0:Bytes, c1:Bytes, c2:Bytes):Float {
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

	static function integrate(n:Int, p:Bytes, v:Bytes) {
		for (i in 0...3 * n) {
			var o = i << 2;
			p.setF32(o, p.getF32(o) + v.getF32(o) * DT);
		}
	}

	static function steer(n:Int, t:Bytes, p:Bytes, v:Bytes) {
		for (i in 0...n) {
			var o = get(t.getI32(i << 3), t.getI32((i << 3) + 4));
			if (o == null)
				continue;
			var a = i * 12;
			var dx:Single = o.getF32(0) - p.getF32(a);
			var dy:Single = o.getF32(4) - p.getF32(a + 4);
			var dz:Single = o.getF32(8) - p.getF32(a + 8);
			var s:Single = STEER_GAIN * DT / Math.sqrt(dx * dx + dy * dy + dz * dz + 1.0);
			v.setF32(a, v.getF32(a) + dx * s);
			v.setF32(a + 4, v.getF32(a + 4) + dy * s);
			v.setF32(a + 8, v.getF32(a + 8) + dz * s);
		}
	}

	static function flock(n:Int, p:Bytes, v:Bytes) {
		var an = anchors;
		for (k in 0...ANCHORS) {
			var o = get(k, 1);
			an.setF32(k * 12, o.getF32(0));
			an.setF32(k * 12 + 4, o.getF32(4));
			an.setF32(k * 12 + 8, o.getF32(8));
		}
		var c:Single = COHESION * DT;
		for (i in 0...n) {
			var a = i * 12;
			var x = p.getF32(a), y = p.getF32(a + 4), z = p.getF32(a + 8);
			var best:Single = Math.POSITIVE_INFINITY;
			var bi = 0;
			for (k in 0...ANCHORS) {
				var dx:Single = an.getF32(k * 12) - x;
				var dy:Single = an.getF32(k * 12 + 4) - y;
				var dz:Single = an.getF32(k * 12 + 8) - z;
				var d2:Single = dx * dx + dy * dy + dz * dz;
				if (d2 < best) {
					best = d2;
					bi = k;
				}
			}
			v.setF32(a, v.getF32(a) + (an.getF32(bi * 12) - x) * c);
			v.setF32(a + 4, v.getF32(a + 4) + (an.getF32(bi * 12 + 4) - y) * c);
			v.setF32(a + 8, v.getF32(a + 8) + (an.getF32(bi * 12 + 8) - z) * c);
		}
	}

	static function bounds(n:Int, p:Bytes, v:Bytes) {
		for (i in 0...3 * n) {
			var o = i << 2;
			var x = p.getF32(o);
			if (x > BOUND) {
				p.setF32(o, BOUND);
				v.setF32(o, -v.getF32(o));
			} else if (x < -BOUND) {
				p.setF32(o, -BOUND);
				v.setF32(o, -v.getF32(o));
			}
		}
	}

	static function cull(n:Int, p:Bytes, f:Bytes) {
		for (i in 0...n) {
			var a = i * 12;
			var x = p.getF32(a), y = p.getF32(a + 4), z = p.getF32(a + 8);
			f.setI32(i << 3, x * x + y * y + z * z < VIEW_R2 ? 1 : 0);
		}
	}

	static function regen(n:Int, h:Bytes) {
		for (i in 0...n) {
			var a = i * 12;
			var hp:Single = h.getF32(a) + h.getF32(a + 8) * DT;
			if (hp < 0)
				hp = 0;
			var max = h.getF32(a + 4);
			if (hp > max)
				hp = max;
			h.setF32(a, hp);
		}
	}

	static function cooldown(n:Int, c:Bytes) {
		for (i in 0...n) {
			var a = i << 3;
			var t:Single = c.getF32(a) - DT;
			if (t <= 0)
				t += c.getF32(a + 4);
			c.setF32(a, t);
		}
	}

	static function count(n:Int, h:Bytes, f:Bytes):Float {
		var k = 0;
		for (i in 0...n) {
			if (f.getI32(i << 3) != 0 && h.getF32(i * 12) < 0.5 * h.getF32(i * 12 + 4))
				k++;
		}
		return k;
	}

	static function random(n:Int, t:Bytes, a:Bytes) {
		for (i in 0...n) {
			var o = get(t.getI32(i << 3), t.getI32((i << 3) + 4));
			if (o == null)
				continue;
			var b = i * 12;
			a.setF32(b, a.getF32(b) + o.getF32(0));
			a.setF32(b + 4, a.getF32(b + 4) + o.getF32(4));
			a.setF32(b + 8, a.getF32(b + 8) + o.getF32(8));
		}
	}

	static function sendSys(n:Int, e:Bytes, h:Bytes) {
		for (i in 0...n) {
			var lo = e.getI32(i << 3);
			if ((lo + frame) % every == 0)
				send(lo, e.getI32((i << 3) + 4), h.getF32(i * 12));
		}
	}

	// Event records: entity (two u32s), amount (f32), padding.
	static function read(n:Int, r:Bytes):Float {
		var sum = 0.0;
		for (i in 0...n)
			sum += r.getF32((i << 4) + 8);
		return sum;
	}
}
