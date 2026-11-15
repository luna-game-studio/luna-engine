// A throw passes through the frames between it and its catch.
function thrower(v) { throw v; }
function middle(v) { thrower(v); print("not reached"); }
try { middle(42); } catch (e) { print("caught", e); }

// The catch binding is the block's own.
var e = "outer";
try { throw "inner"; } catch (e) { print(e); var hoisted = 1; let local = 2; }
print(e, hoisted, typeof local);
try { throw 1; } catch { print("no binding"); }

// finally runs on return, break, continue and throw.
function f1() { try { return "try"; } finally { print("finally 1"); } }
print(f1());
function f2() { try { return "try"; } finally { return "finally"; } }
print(f2());
function f3() {
  for (var i = 0; i < 3; i++) {
    try {
      if (i == 1) continue;
      if (i == 2) break;
      print("body", i);
    } finally {
      print("finally", i);
    }
  }
  return i;
}
print(f3());
function f4() {
  try {
    try { throw "e"; } finally { print("inner finally"); }
  } catch (x) {
    return "outer caught " + x;
  }
}
print(f4());
function f5() {
  try { throw "a"; } catch (x) { throw x + "b"; } finally { print("finally 5"); }
}
try { f5(); } catch (x) { print(x); }
function f6() { try { throw "lost"; } finally { return "swallowed"; } }
print(f6());
function f7() {
  try {
    try { return "value"; } finally { print("first"); }
  } finally {
    print("second");
  }
}
print(f7());
function f8() { var x = 1; try { return x; } finally { x = 2; print("x set"); } }
print(f8());
function f9() {
  for (var i = 0; i < 2; i++) {
    try { continue; } finally { if (i == 1) return "left in finally"; }
  }
}
print(f9());
out: { try { break out; } finally { print("left block"); } }

// What the engine throws is caught like anything else.
try { null.x; } catch (err) { print(err.name, typeof err.message); }
try { undefinedVariable; } catch (err) { print(err.name); }
try { (void 0)(); } catch (err) { print(err.name); }

// Each frame's finally runs as the exception passes.
function level(n) {
  try { if (n == 0) throw "bottom"; level(n - 1); } finally { print("unwind", n); }
}
try { level(2); } catch (x) { print(x); }
try { try { throw 1; } catch (x) { throw x + 1; } } catch (y) { print(y); }
var log = "";
for (var i = 0; i < 2; i++) { try { log += "t"; } catch (x) { log += "c"; } finally { log += "f"; } }
print(log);

// Recursion without end is an error that can be caught.
function forever() { return forever() + 1; }
try { forever(); } catch (err) { print(err.name); }

function last() { throw "nothing catches this"; }
last();
