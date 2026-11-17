// A class's own binding of its name: inside a class declaration it is apart from the
// binding the declaration makes outside, immutable and initialised once the class is
// made; the outer binding is initialised only after the static fields and blocks have
// run. Nothing here is implementation-defined; official QuickJS and luna-js both follow
// ECMA-262.
var probeHeritage, setHeritage;
class C extends (probeHeritage = function () { return C; }, setHeritage = function () { C = null; }, Object) {
  method() { return C; }
  viaEval() { return eval('C'); }
  assign() { C = 1; }
  static field = C;
  static { this.block = C; }
}
var cls = C;
C = null;
out(cls.prototype.method() === cls, probeHeritage() === cls, cls.prototype.viaEval() === cls);
out(cls.field === cls, cls.block === cls, C);
try { setHeritage(); out('assigned'); } catch (e) { out(e.constructor.name); }
try { cls.prototype.assign(); out('assigned'); } catch (e) { out(e.constructor.name); }
out(probeHeritage() === cls);
try { class H extends H {} } catch (e) { out(e.constructor.name); }
var probe = function () { return D; }, seen;
class D { static { try { seen = probe() === D; } catch (e) { seen = e.constructor.name; } } }
out(seen, probe() === D);
var F = class G { m() { return G; } assign() { G = 1; } };
var f = F;
F = null;
out(f.prototype.m() === f);
try { f.prototype.assign(); out('assigned'); } catch (e) { out(e.constructor.name); }
