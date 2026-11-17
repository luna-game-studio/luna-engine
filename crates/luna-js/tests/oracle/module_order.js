// The order in which a graph of modules evaluates: a cycle, a diamond and modules that
// await at their top level, as ECMA-262's asynchronous evaluation orders them. Nothing
// here is implementation-defined; official QuickJS and luna-js both follow ECMA-262.
var log = [];
//# module main.js
import { a } from './a.js';
import './d.js';
log.push('main ' + a);
await null;
out(log);
//# module a.js
import { b } from './b.js';
export let a = 'a';
log.push('a ' + b);
await 0;
log.push('a after await');
//# module b.js
import { a } from './a.js';
import './c.js';
export const b = 'b';
try { log.push('b sees ' + a); } catch (e) { log.push('b: ' + e.name); }
//# module c.js
log.push('c start');
await Promise.resolve();
log.push('c end');
//# module d.js
import './c.js';
import { b } from './b.js';
log.push('d ' + b);
