// Async generators, for await, and the request queue.
async function* counter(limit) {
  for (var i = 0; i < limit; i++) {
    var sent = yield i;
    if (sent) print('sent', sent);
  }
  return 'done';
}

async function main() {
  for await (var v of counter(3)) print('for await', v);
  for await (var w of [1, Promise.resolve(2), 3]) print('array of promises', w);

  // yield awaits its operand.
  async function* awaiting() { yield Promise.resolve('awaited operand'); }
  for await (var x of awaiting()) print(x);

  // Requests queue and are answered in order.
  var g = counter(2);
  var all = await Promise.all([g.next(), g.next('a'), g.next('b'), g.next()]);
  var answers = [];
  for (var r of all) answers.push(JSON_like(r));
  print(answers.join(' '));

  // return() while a next() is pending.
  var log = [];
  async function* slow() {
    try {
      await null;
      yield 'first';
      yield 'second';
    } finally {
      log.push('finally');
    }
  }
  var s = slow();
  var pending = s.next();
  var returned = s.return('stop');
  var [p1, p2] = await Promise.all([pending, returned]);
  print(p1.value, p1.done, p2.value, p2.done, log.join());
  print(JSON_like(await s.next()));

  // return() on one not started, and awaiting the value.
  var fresh = counter(5);
  print(JSON_like(await fresh.return(Promise.resolve('early return'))));
  print(JSON_like(await fresh.next()));

  // throw() into a suspended one.
  async function* catching() {
    try { yield 1; } catch (e) { yield 'caught ' + e; }
  }
  var c = catching();
  await c.next();
  print(JSON_like(await c.throw('boom')));

  // break closes the async iterator.
  var closed = [];
  async function* closable() { try { yield 1; yield 2; } finally { closed.push('closed'); } }
  for await (var y of closable()) break;
  print(closed.join());

  // yield* delegates to an async generator and to a sync iterable.
  async function* delegating() {
    var r = yield* counter(2);
    print('delegate returned', r);
    yield* ['sync', Promise.resolve('sync promise')];
  }
  var seen = [];
  for await (var z of delegating()) seen.push(z);
  print(seen.join());

  // Prototypes.
  var AsyncGeneratorFunction = Object.getPrototypeOf(async function* () {});
  print(Object.prototype.toString.call(AsyncGeneratorFunction), Object.prototype.toString.call(counter(1)));
  print(typeof counter(1)[Symbol.asyncIterator], Object.getPrototypeOf(counter.prototype) === AsyncGeneratorFunction.prototype);
}

function JSON_like(result) { return result.value + '/' + result.done; }

main().then(() => print('main done'), e => print('main failed', e));
