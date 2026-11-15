// yield* delegates to arrays, generators and custom iterators.
function* inner() {
  var a = yield 'inner 1';
  print('inner got', a);
  var b = yield 'inner 2';
  print('inner got', b);
  return 'inner result';
}
function* outer() {
  yield* [1, 2];
  var result = yield* inner();
  print('result', result);
  yield* 'ab';
}
var o = outer();
var values = [];
for (var step = o.next(); !step.done; step = o.next('sent ' + values.length)) values.push(step.value);
print(values.join());

// next, return and throw reach a custom iterator.
var calls = [];
var custom = {
  [Symbol.iterator]() { return this; },
  next(v) { calls.push('next ' + v); return { value: 'n', done: false }; },
  return(v) { calls.push('return ' + v); return { value: 'r', done: true }; },
  throw(e) { calls.push('throw ' + e); return { value: 't', done: false }; },
};
function* delegating() { var r = yield* custom; calls.push('after ' + r); }
var d = delegating();
d.next('first');
d.next('second');
print(JSON_like(d.throw('oops')));
print(JSON_like(d.return('stop')));
print(calls.join(' | '));

function JSON_like(result) { return result.value + '/' + result.done; }

// Closing the outer generator closes the inner one.
var log = [];
function* closable() { try { yield 1; yield 2; } finally { log.push('inner closed'); } }
function* wrapper() { try { yield* closable(); } finally { log.push('outer closed'); } }
for (var x of wrapper()) break;
print(log.join());

// An inner iterator without throw is closed, and a TypeError thrown.
var closedNoThrow = 0;
var noThrow = {
  [Symbol.iterator]() { return this; },
  next() { return { value: 1, done: false }; },
  return() { closedNoThrow++; return {}; },
};
function* overNoThrow() { yield* noThrow; }
var t = overNoThrow();
t.next();
try { t.throw(new Error('x')); } catch (e) { print(e.constructor.name, closedNoThrow); }

// The inner iterator's result objects are passed through as they are.
var shared = { value: 'same', done: false, extra: 'kept' };
var passing = { [Symbol.iterator]() { return { next() { return shared; } }; } };
function* passThrough() { yield* passing; }
var p = passThrough().next();
print(p === shared, p.extra);

// A return() that the inner iterator lacks returns the outer generator at once.
var plain = { [Symbol.iterator]() { return { next() { return { value: 0, done: false }; } }; } };
function* overPlain() { try { yield* plain; } finally { print('outer finally'); } }
var q = overPlain();
q.next();
var ended = q.return('bye');
print(ended.value, ended.done);

// A generator that delegates to itself through a nested call.
function* tree(depth) {
  yield depth;
  if (depth > 0) { yield* tree(depth - 1); yield* tree(depth - 1); }
}
print([...tree(3)].join(''));
