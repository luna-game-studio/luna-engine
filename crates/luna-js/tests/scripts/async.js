// Async functions: await of values, promises and thenables, in the order of the jobs.
var log = [];
async function values() {
  log.push('start');
  var a = await 1;
  log.push('after value ' + a);
  var b = await Promise.resolve(2);
  log.push('after promise ' + b);
  var c = await { then(resolve) { resolve(3); } };
  log.push('after thenable ' + c);
  return a + b + c;
}
var result = values();
log.push('called');
Promise.resolve().then(() => log.push('tick 1')).then(() => log.push('tick 2'))
  .then(() => log.push('tick 3')).then(() => log.push('tick 4')).then(() => log.push('tick 5'));
result.then(v => { log.push('result ' + v); });
setTimeoutLike(() => print(log.join(' | ')));

function setTimeoutLike(f) {
  var p = Promise.resolve();
  for (var i = 0; i < 12; i++) p = p.then(() => {});
  p.then(f);
}

// try and finally around await, and a rejection thrown at the await.
async function guarded() {
  try {
    await Promise.reject(new Error('rejected'));
    print('not here');
  } catch (e) {
    print('caught', e.message);
    return 'from catch';
  } finally {
    print('finally');
    await null;
    print('after await in finally');
  }
}
guarded().then(v => print('guarded', v));

// A throw before any await still gives a rejected promise.
async function early() { throw new RangeError('early'); }
var p = early();
print('early gives', p instanceof Promise);
p.catch(e => print('early', e.constructor.name));

// An async arrow captures this; an async method has its own.
var holder = {
  name: 'holder',
  run() { return (async () => this.name + ' via arrow')(); },
  async method() { await null; return this.name + ' via method'; },
};
holder.run().then(print);
holder.method().then(print);
class Counter {
  #count = 0;
  async increment(by) { await null; this.#count += by; return this.#count; }
}
var counter = new Counter();
counter.increment(2).then(v => print('counter', v));

// Parameters' errors reject; arguments and defaults work.
async function params(a = (() => { throw 'in default'; })()) { return a; }
params().catch(r => print('params', r));
async function args() { return arguments.length; }
args(1, 2, 3).then(n => print('arguments', n));

// Awaiting in a loop, and returning a promise adopts it.
async function sum(list) { var total = 0; for (var x of list) total += await x; return total; }
sum([1, Promise.resolve(2), 3]).then(v => print('sum', v));
async function adopt() { return Promise.resolve('adopted'); }
adopt().then(v => print(v));
print('the script ends first');

// Prototypes.
var AsyncFunction = Object.getPrototypeOf(async function () {});
print(Object.prototype.toString.call(AsyncFunction), Object.getPrototypeOf(AsyncFunction) === Function.prototype);
print('prototype' in values, values.length, typeof args());
