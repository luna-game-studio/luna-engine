// The page's side of the WebAssembly lowering's tests: instantiates the engine stand-in and a
// generated module against it as `luna.script`'s page-side code does (the functions the module
// imports taken from the stand-in's table, the module's own put into it), then answers one
// request per line of standard input with one line of JSON.
//
//   node run.mjs <standin.wasm> <module.wasm> <link.json>
import fs from "node:fs";
import readline from "node:readline";

const [standinPath, modulePath, linkPath] = process.argv.slice(2);
const standin = (await WebAssembly.instantiate(fs.readFileSync(standinPath), {})).instance.exports;
const table = standin.__indirect_function_table, memory = standin.memory;
const bytes = fs.readFileSync(modulePath);
const module = new WebAssembly.Module(bytes);
// `{ids, entries, texts, functions, rt: {name: index}}`.
const link = JSON.parse(fs.readFileSync(linkPath));
link.base = table.length;
table.grow(link.functions);
const rt = {};
for (const i of WebAssembly.Module.imports(module)) {
  if (i.module === "rt") rt[i.name] = table.get(standin.standin_rt(link.rt[i.name]));
}
const base = new WebAssembly.Global({ value: "i32", mutable: false }, link.base);
new WebAssembly.Instance(module, { rt, env: { memory, table, base } });

/** What the module is, without running it. */
function probe() {
  let installed = 0;
  for (let k = 0; k < link.functions; k++) installed += table.get(link.base + k) !== null;
  return { valid: WebAssembly.validate(bytes), installed, imports: WebAssembly.Module.imports(module) };
}

function run(request) {
  const text = Buffer.from(JSON.stringify({ link, run: request }));
  const at = standin.standin_alloc(text.length);
  new Uint8Array(memory.buffer, at, text.length).set(text);
  const reply = standin.standin_run(at, text.length);
  const length = new DataView(memory.buffer).getUint32(reply, true);
  return Buffer.from(new Uint8Array(memory.buffer, reply + 4, length)).toString();
}

/** How many functions of the module whose only file is `source` the stand-in types, lowers
 *  and writes as WebAssembly, on this engine's stack (4294967295 when it is refused). */
function lower(source) {
  const text = Buffer.from(source);
  const at = standin.standin_alloc(text.length);
  new Uint8Array(memory.buffer, at, text.length).set(text);
  return JSON.stringify({ typed: standin.standin_lower(at, text.length) >>> 0 });
}

for await (const line of readline.createInterface({ input: process.stdin })) {
  const request = JSON.parse(line);
  const answer = request.probe ? JSON.stringify(probe()) : request.lower ? lower(request.lower) : run(request);
  process.stdout.write(answer + "\n");
}
