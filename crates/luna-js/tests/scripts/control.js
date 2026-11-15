if (1) print("then"); else print("else");
if (0) print("then"); else if ("") print("second"); else if ("x") print("third"); else print("last");

var total = 0;
for (var i = 0; i < 5; i++) total += i;
print(total, i);

var n = 0;
while (n < 3) n++;
do { n += 10; } while (n < 3);
print(n);

// continue and break, with and without labels.
var seen = "";
for (var a = 0; a < 5; a++) {
  if (a == 1) continue;
  if (a == 4) break;
  seen += a;
}
print(seen);
seen = "";
outer: for (var b = 0; b < 3; b++) {
  for (var c = 0; c < 3; c++) {
    if (c == 1) continue outer;
    if (b == 2) break outer;
    seen += b + "" + c + " ";
  }
}
print(seen, b, c);
block: {
  seen = "in";
  if (seen) break block;
  seen = "not reached";
}
print(seen);
var w = 0;
again: while (true) {
  w++;
  do {
    if (w < 3) continue again;
    break again;
  } while (true);
}
print(w);

// for with let: the body sees the binding of its own iteration.
var sum = 0;
for (let j = 0; j < 3; j++) { let j2 = j * 2; sum += j2; }
print(sum, typeof j);
for (let q = 0, r = 10; q < r; q += 4, r -= 1) print(q, r);
for (;;) { break; }

// switch: strict comparison, fall-through, default in the middle.
var out = "";
var values = [1, "1", 2, 3, 4, 5];
for (var v = 0; v < values.length; v++) {
  switch (values[v]) {
    case 1: out += "one ";
    case 2: out += "two "; break;
    default: out += "other ";
    case 3: out += "three "; break;
    case 4: { out += "four "; break; }
  }
  out += "| ";
}
print(out);
switch (0) { }
switch (1) { default: print("only default"); }
label: switch (1) { case 1: for (;;) { break label; } }
var t = 0;
for (var u = 0; u < 4; u++) { switch (u) { case 1: continue; case 2: break; default: t += 10; } t++; }
print(t);

// Conditional, logical and comma expressions.
print(1 ? "a" : "b", 0 ? "a" : "b", 0 || "x", 1 && "y", 0 && "y", "" || 0, (1, 2, 3), null ?? "d", 0 ?? "d");
var count = 0;
0 && count++;
1 || count++;
1 && count++;
print(count);
