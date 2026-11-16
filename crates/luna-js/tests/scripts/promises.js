// Promises: the order reactions run in, thenables, and the statics.
var log = [];
var a = Promise.resolve('a');
var b = Promise.resolve('b');
a.then(v => log.push(v + 1)).then(() => log.push('a2')).then(() => log.push('a3'));
b.then(v => log.push(v + 1)).then(() => log.push('b2')).then(() => log.push('b3'));

// A thenable takes one more job to adopt than a plain value.
var thenable = { then(resolve) { log.push('then called'); resolve('thenable'); } };
Promise.resolve(thenable).then(v => log.push(v));
new Promise(resolve => resolve(Promise.resolve('nested'))).then(v => log.push(v));
Promise.resolve().then(() => Promise.resolve('returned')).then(v => log.push(v));

Promise.resolve().then(() => {}).then(() => {}).then(() => {}).then(() => {}).then(() => {
  print(log.join(' | '));
});

// all and allSettled keep the order of their input; race takes the first.
var slow = new Promise(resolve => Promise.resolve().then(() => Promise.resolve()).then(() => resolve('slow')));
Promise.all([slow, 'plain', Promise.resolve('fast')]).then(values => print('all', values.join()));
Promise.allSettled([Promise.reject(new Error('no')), slow, 3]).then(results => {
  var described = [];
  for (var r of results) described.push(r.status + ':' + (r.status === 'fulfilled' ? r.value : r.reason.message));
  print('allSettled', described.join());
});
Promise.all([1, Promise.reject('first'), Promise.reject('second')]).catch(e => print('all rejected', e));
Promise.race([slow, Promise.resolve('quick')]).then(v => print('race', v));
Promise.race([]).then(() => print('never'));

// any rejects with an AggregateError of the reasons, in order.
Promise.any([Promise.reject(1), Promise.reject(2)]).catch(e => {
  print('any', e.constructor.name, e.errors.join(), e instanceof AggregateError);
});
Promise.any([Promise.reject(1), 'ok']).then(v => print('any', v));

// try with a throwing callback, and with arguments.
Promise.try(() => { throw new TypeError('thrown'); }).catch(e => print('try', e.constructor.name, e.message));
Promise.try((x, y) => x + y, 2, 3).then(v => print('try', v));

// withResolvers.
var resolvers = Promise.withResolvers();
resolvers.promise.then(v => print('withResolvers', v));
resolvers.resolve('resolved later');
resolvers.resolve('ignored');

// finally passes the value or the reason through.
Promise.resolve('kept').finally(() => 'replaced?').then(v => print('finally', v));
Promise.reject('reason').finally(() => {}).catch(r => print('finally', r));
Promise.resolve(1).finally(() => { throw 'from finally'; }).catch(r => print('finally', r));

// A resolve with itself is a TypeError; an executor that throws rejects.
var self = new Promise(resolve => Promise.resolve().then(() => resolve(self)));
self.catch(e => print('self', e.constructor.name));
new Promise(() => { throw 'executor'; }).catch(r => print('executor', r));

// Subclasses and species.
class MyPromise extends Promise {}
var mine = MyPromise.resolve(5);
print(mine instanceof MyPromise, mine.then(x => x) instanceof MyPromise, Promise.resolve(mine) === mine);
print(Object.prototype.toString.call(mine), typeof Promise.prototype.then, Promise.length);

// Promise.try gives back a promise its callback returns, as Promise.resolve would.
var kept = Promise.resolve('kept');
print(Promise.try(() => kept) === kept, MyPromise.try(() => mine) === mine, Promise.try(() => mine) === mine);
Promise.try((a, b) => a + b, 2, 3).then(v => print('try', v));
Promise.try(() => { throw 'thrown'; }).catch(r => print('try', r));
