// Generators: values in and out, iteration, closing and throwing.
function* conversation() {
  var name = yield 'who are you?';
  var mood = yield 'hello ' + name;
  return name + ' is ' + mood;
}
var c = conversation();
print(c.next('ignored').value);
print(c.next('Ada').value);
var last = c.next('happy');
print(last.value, last.done);
print(c.next().value, c.next().done);

// In for…of and spread.
function* range(from, to) { for (var i = from; i < to; i++) yield i; }
var seen = [];
for (var n of range(0, 4)) seen.push(n);
print(seen.join(), [...range(5, 8)].join(), Math.pow(...range(2, 4)));

// An infinite generator closed by break runs its finally block.
var log = [];
function* naturals() {
  try {
    for (var i = 0; ; i++) yield i;
  } finally {
    log.push('closed at ' + i);
  }
}
for (var k of naturals()) if (k === 3) break;
print(log.join());

// return(v) and throw(e) on a suspended generator.
function* guarded() {
  try {
    yield 1;
    yield 2;
  } finally {
    log.push('finally ran');
  }
}
var g = guarded();
g.next();
var returned = g.return('early');
print(returned.value, returned.done, log.join(' | '));
var h = guarded();
h.next();
try { h.throw(new Error('boom')); } catch (e) { print('rethrown', e.message); }
print(h.next().done);

// A yield in a try whose catch yields again.
function* recovering() {
  while (true) {
    try {
      var got = yield 'waiting';
      print('got', got);
    } catch (e) {
      yield 'recovered from ' + e;
    }
  }
}
var r = recovering();
print(r.next().value);
print(r.next('x').value);
print(r.throw('trouble').value);
print(r.next().value);

// A finally block that yields while the generator is being closed.
function* stubborn() {
  try { yield 'a'; } finally { yield 'from finally'; print('after the finally yield'); }
}
var s = stubborn();
s.next();
var first = s.return('done');
print(first.value, first.done);
var second = s.next();
print(second.value, second.done);

// Generators keep this, arguments and their own closure.
var holder = {
  base: 10,
  *values() { for (var i = 0; i < arguments.length; i++) yield this.base + arguments[i]; },
};
print([...holder.values(1, 2, 3)].join());

// toString tags and the prototype chain.
var GeneratorFunction = Object.getPrototypeOf(function* () {});
print(Object.prototype.toString.call(range(0, 1)), Object.prototype.toString.call(range));
print(Object.getPrototypeOf(range) === GeneratorFunction, typeof range(0, 0)[Symbol.iterator]);
var iterator = range(0, 1);
print(iterator[Symbol.iterator]() === iterator);

// A generator's parameters are bound when it is called; its body when first resumed.
function* defaults(a = print('default evaluated')) { print('body'); }
var d = defaults();
print('called');
d.next();

// Destructuring from a generator closes it.
var closedLog = [];
function* three() { try { yield 1; yield 2; yield 3; } finally { closedLog.push('closed'); } }
var [one, two] = three();
print(one, two, closedLog.join());
