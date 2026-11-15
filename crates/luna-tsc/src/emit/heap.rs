//! Emitting the values JavaScript holds by reference: objects, arrays and maps of the call's
//! heap (`rt::Heap`), which compiled code holds as shared references `&'h T`; the events a
//! system reads, the module's cells and `try`.

use super::*;
use crate::check::{ident, read_type};
use crate::ir::{Head, Method};

/// Whether a value of type `ty` holds a reference into the heap.
pub(super) fn borrows(shapes: &[Shape], ty: &Ty) -> bool {
    match ty.real() {
        Ty::Obj(_) | Ty::Arr(_) | Ty::Map(..) => true,
        Ty::Opt(t) => borrows(shapes, &t),
        Ty::Rec(s) => match &shapes[s] {
            Shape::Value { fields, .. } => fields.iter().any(|(_, t)| borrows(shapes, t)),
            Shape::Layout { .. } => false,
            Shape::Object { .. } => true,
        },
        _ => false,
    }
}

const PHANTOM: &str = "_h: std::marker::PhantomData";

impl Em<'_, '_> {
    /// The struct of an object shape: a cell per field.
    pub(super) fn object_struct(&self, rust: &str, fields: &[(String, Ty)]) -> String {
        let fs: String = fields
            .iter()
            .map(|(n, t)| format!("    {}: std::cell::Cell<{}>,\n", ident(n), self.ty(t)))
            .collect();
        format!(
            "struct {rust}<'h> {{\n{fs}    _h: std::marker::PhantomData<&'h ()>,\n}}\n\n\
             // SAFETY: cells of numbers and of references, which dropping does not read.\n\
             unsafe impl rt::Held for {rust}<'_> {{}}\n\n"
        )
    }

    /// The element type of the array `e` is.
    fn elem(&self, e: &Expr) -> Ty {
        match e.ty.real() {
            Ty::Arr(t) => *t,
            _ => unreachable!("an array"),
        }
    }

    /// Element `j` of array field `f` of record `t` set to `v`, an optional value of type
    /// `inner`: `undefined` is stored as the runtime's encoder stores it, in element 0 as the
    /// number `j` for an entity or a boolean, as NaN or 0 otherwise.
    pub(super) fn store_element(
        &mut self,
        t: &str,
        f: &crate::decl::Field,
        j: usize,
        v: &Expr,
        inner: &Ty,
    ) -> String {
        let x = self.temp();
        let some = self.store(f.kind, &Expr::new(inner.clone(), E::Local(x.clone())));
        let name = ident(&f.name);
        let undefined = match f.kind {
            FieldKind::Entity => format!("{t}.{name}[0] = rt::Entity::from_number({j}.0_f64)"),
            FieldKind::Bool => format!("{t}.{name}[0] = u8::from({j} != 0)"),
            FieldKind::F32 => format!("{t}.{name}[{j}] = f32::NAN"),
            FieldKind::F64 => format!("{t}.{name}[{j}] = f64::NAN"),
            _ => format!("{t}.{name}[{j}] = 0"),
        };
        let v = self.expr(v);
        format!("match {v} {{ Some({x}) => {t}.{name}[{j}] = {some}, None => {undefined} }};")
    }

    /// A new object of `rust` with the field initialisers `inits`.
    fn alloc(rust: &str, inits: &[String]) -> String {
        let mut all = inits.to_vec();
        all.push(PHANTOM.to_string());
        format!("hp.alloc({rust} {{ {} }})", all.join(", "))
    }

    pub(super) fn heap_expr(&mut self, x: &Expr) -> String {
        match &x.e {
            E::With { name, value, body } => {
                let v = self.expr(value);
                format!("({{ let {name} = {v}; {} }})", self.expr(body))
            }
            E::Object { shape, fields } => {
                let Shape::Object {
                    rust,
                    fields: names,
                } = self.shape(*shape).clone()
                else {
                    unreachable!("an object's shape")
                };
                let inits: Vec<String> = fields
                    .iter()
                    .map(|(k, v)| {
                        let (n, t) = &names[*k];
                        format!("{}: std::cell::Cell::new({})", ident(n), self.conv(v, t))
                    })
                    .collect();
                Self::alloc(&rust, &inits)
            }
            E::ToObj(a) => {
                let (from, optional) = match a.ty.real() {
                    Ty::Opt(t) => (*t, true),
                    t => (t, false),
                };
                let to = match x.ty.real() {
                    Ty::Opt(t) => *t,
                    t => t,
                };
                let (Ty::Rec(s), Ty::Obj(o)) = (from, to) else {
                    unreachable!("a record to an object")
                };
                let Shape::Object { rust, fields } = self.shape(o).clone() else {
                    unreachable!("an object's shape")
                };
                let r = self.temp();
                let inits: Vec<String> = fields
                    .iter()
                    .enumerate()
                    .map(|(k, (n, t))| {
                        let v = match self.shape(s) {
                            Shape::Layout { layout, .. } => {
                                let f = &layout.fields[k];
                                let read_as = read_type(f.kind).expect("no BigInt in an object");
                                let name = ident(&f.name);
                                match t {
                                    Ty::Arr(el) if f.count != 1 => format!(
                                        "rt::JsArray::<{}>::new(hp, {r}.{name}.iter().map(|__x| {}).collect())",
                                        self.ty(el),
                                        cv(read("(*__x)".into(), f.kind), &read_as, el)
                                    ),
                                    t => cv(read(format!("{r}.{name}"), f.kind), &read_as, t),
                                }
                            }
                            Shape::Value { fields, .. } => {
                                cv(format!("{r}.{}", ident(&fields[k].0)), &fields[k].1, t)
                            }
                            Shape::Object { .. } => unreachable!("a record by value"),
                        };
                        format!("{}: std::cell::Cell::new({v})", ident(n))
                    })
                    .collect();
                let alloc = Self::alloc(&rust, &inits);
                let a = self.expr(a);
                if optional {
                    format!("({a}).map(|{r}| {alloc})")
                } else {
                    format!("({{ let {r} = {a}; {alloc} }})")
                }
            }
            E::FieldArray(r, k) => {
                let Ty::Rec(s) = r.ty.real() else {
                    unreachable!("a record by value")
                };
                let Shape::Layout { layout, .. } = self.shape(s).clone() else {
                    unreachable!("a layout's array field")
                };
                let f = &layout.fields[*k];
                let el = self.elem(x);
                let read_as = read_type(f.kind).expect("no BigInt in an array");
                let rv = self.expr(r);
                format!(
                    "rt::JsArray::<{}>::new(hp, ({rv}).{}.iter().map(|__x| {}).collect())",
                    self.ty(&el),
                    ident(&f.name),
                    cv(read("(*__x)".into(), f.kind), &read_as, &el)
                )
            }
            E::Array(items) => {
                let el = self.elem(x);
                let vs: Vec<String> = items.iter().map(|v| self.conv(v, &el)).collect();
                format!(
                    "rt::JsArray::<{}>::new(hp, vec![{}])",
                    self.ty(&el),
                    vs.join(", ")
                )
            }
            E::Filled { site, len, value } => {
                let el = self.elem(x);
                let n = self.num(len);
                let v = self.conv(value, &el);
                // The length is checked before the value is evaluated.
                let (t, ty) = (self.temp(), self.ty(&el));
                format!(
                    "({{ let {t} = rt::JsArray::<{ty}>::length({site}, {n})?; rt::JsArray::<{ty}>::filled(hp, {t}, {v}) }})"
                )
            }
            E::NewMap => {
                let Ty::Map(k, v) = x.ty.real() else {
                    unreachable!("a map")
                };
                format!("rt::JsMap::<{}, {}>::new(hp)", self.ty(&k), self.ty(&v))
            }
            E::Method {
                op,
                recv,
                args,
                site,
            } => self.method(*op, recv, args, *site),
            E::EvLen(n) => format!("({n}.len() as f64)"),
            E::EvNext(n) => format!("{n}.next()"),
            E::EvHead(n, head, row) => {
                let get = match head {
                    Head::Seq => "seq",
                    Head::Step => "step",
                    Head::Resimulating => "resimulating",
                };
                format!("{n}.{get}({} as usize)?", self.expr(row))
            }
            E::EvField {
                name,
                shape,
                field,
                elem,
                row,
            } => {
                let Shape::Layout { layout, .. } = self.shape(*shape).clone() else {
                    unreachable!("a channel's layout")
                };
                let f = &layout.fields[*field];
                let at = if f.count == 1 {
                    String::new()
                } else {
                    format!("[{elem}]")
                };
                let row = self.expr(row);
                read(
                    format!("{name}.record({row} as usize)?.{}{at}", ident(&f.name)),
                    f.kind,
                )
            }
            E::Cell(k) => format!("cx.cell({}, {}, {k})?", self.cell_site, self.cells),
            _ => unreachable!("written by `expr`"),
        }
    }

    /// Element `key` of array field `k` of record `rec` by value, or with no key its length,
    /// read from the record: the array a script reads there is new, so no other read sees it.
    fn field_element(&mut self, rec: &Expr, k: usize, key: Option<&Expr>, arr: &Expr) -> String {
        let Ty::Rec(s) = rec.ty.real() else {
            unreachable!("a record by value")
        };
        let Shape::Layout { layout, .. } = self.shape(s).clone() else {
            unreachable!("a layout's array field")
        };
        let f = &layout.fields[k];
        let field = format!("({}).{}", self.expr(rec), ident(&f.name));
        let Some(key) = key else {
            return format!("({field}.len() as f64)");
        };
        let el = self.elem(arr);
        let read_as = read_type(f.kind).expect("no BigInt in an array");
        let x = cv(read("(*__x)".into(), f.kind), &read_as, &el);
        // The record is read before the key, as the array is made before the key is read.
        let key = self.num(key);
        format!(
            "{{ let __arr = {field}; rt::index({key}).and_then(|__i| __arr.get(__i)).map(|__x| {x}) }}"
        )
    }

    fn method(&mut self, op: Method, recv: &Expr, args: &[Expr], site: u32) -> String {
        if let (E::FieldArray(rec, k), Method::Index | Method::Len) = (&recv.e, op) {
            return self.field_element(rec, *k, args.first(), recv);
        }
        let r = self.expr(recv);
        let (elem, key) = match recv.ty.real() {
            Ty::Arr(t) => (*t, Ty::Void),
            Ty::Map(k, v) => (*v, *k),
            _ => unreachable!("an array or a map"),
        };
        // `T | undefined` of elements that are optional themselves is one optional value.
        let flat = if matches!(elem, Ty::Opt(_)) {
            ".flatten()"
        } else {
            ""
        };
        let num = |em: &mut Self, k: usize| args.get(k).map(|a| em.num(a));
        let opt = |v: Option<String>| v.map_or("None".to_string(), |v| format!("Some({v})"));
        let zero = |v: Option<String>| v.unwrap_or("0.0".to_string());
        match op {
            Method::Len => format!("({r}).len()"),
            Method::MapSize => format!("({r}).size()"),
            Method::Index => {
                let k = self.num(&args[0]);
                format!("({r}).get({k}){flat}")
            }
            Method::Push => {
                let v = self.conv(&args[0], &elem);
                format!("({r}).push({site}, {v})?")
            }
            Method::Pop => format!("({r}).pop(){flat}"),
            Method::Slice => {
                let (start, end) = (zero(num(self, 0)), opt(num(self, 1)));
                format!("({r}).slice(hp, {start}, {end})")
            }
            Method::Splice => {
                let (start, count) = (zero(num(self, 0)), opt(num(self, 1)));
                let items: Vec<String> = args.iter().skip(2).map(|a| self.conv(a, &elem)).collect();
                format!(
                    "({r}).splice(hp, {site}, {start}, {count}, &[{}])?",
                    items.join(", ")
                )
            }
            Method::IndexOf | Method::Includes => {
                let x = self.conv(&args[0], &elem);
                let from = zero(num(self, 1));
                let name = if op == Method::IndexOf {
                    "index_of"
                } else {
                    "includes"
                };
                format!("({r}).{name}({x}, {from})")
            }
            Method::Fill => {
                let t = self.temp();
                let x = self.conv(&args[0], &elem);
                let (start, end) = (zero(num(self, 1)), opt(num(self, 2)));
                format!("({{ let {t} = {r}; {t}.fill({x}, {start}, {end}); {t} }})")
            }
            Method::MapGet => format!("({r}).get({}){flat}", self.conv(&args[0], &key)),
            Method::MapHas => format!("({r}).has({})", self.conv(&args[0], &key)),
            Method::MapDelete => format!("({r}).delete({})", self.conv(&args[0], &key)),
            Method::MapSet => {
                let t = self.temp();
                let k = self.conv(&args[0], &key);
                let v = self.conv(&args[1], &elem);
                format!("({{ let {t} = {r}; {t}.set({site}, {k}, {v})?; {t} }})")
            }
        }
    }

    pub(super) fn heap_stmt(&mut self, s: &S, d: usize) -> String {
        let i = indent(d);
        match s {
            S::SetField { obj, field, value } => {
                let Ty::Obj(s) = obj.ty.real() else {
                    unreachable!("an object")
                };
                let Shape::Object { fields, .. } = self.shape(s).clone() else {
                    unreachable!("an object's shape")
                };
                let (n, t) = &fields[*field];
                let o = self.expr(obj);
                let v = self.conv(value, t);
                format!("{i}({o}).{}.set({v});\n", ident(n))
            }
            S::SetIndex {
                arr,
                index,
                value,
                grow,
            } => {
                let el = self.elem(arr);
                let a = self.expr(arr);
                let k = self.num(index);
                let v = self.conv(value, &el);
                match grow {
                    Some(site) => format!("{i}({a}).set_grow({site}, {k}, {v})?;\n"),
                    None => format!("{i}({a}).set({k}, {v});\n"),
                }
            }
            S::ForOf {
                var,
                array,
                label,
                body,
            } => {
                let (a, at) = (self.temp(), self.temp());
                let array = self.expr(array);
                let inner = indent(d + 1);
                format!(
                    "{i}{{\n{inner}let {a} = {array};\n{inner}let mut {at} = 0usize;\n\
                     {inner}{label}: while let Some({var}) = {a}.at({at}) {{\n\
                     {inner}    {at} += 1;\n{}{inner}}}\n{i}}}\n",
                    self.block(body, d + 2)
                )
            }
            S::ForMap {
                key,
                value,
                map,
                label,
                body,
            } => {
                let (m, at) = (self.temp(), self.temp());
                let map = self.expr(map);
                let inner = indent(d + 1);
                format!(
                    "{i}{{\n{inner}let {m} = {map};\n{inner}let {at} = {m}.walk();\n\
                     {inner}{label}: while let Some(({key}, {value})) = {at}.next() {{\n\
                     {}{inner}}}\n{i}}}\n",
                    self.block(body, d + 2)
                )
            }
            S::Count {
                var,
                events,
                label,
                body,
            } => format!(
                "{i}{label}: for {var} in 0..{events}.len() {{\n{}let {var} = {var} as f64;\n{}{i}}}\n",
                indent(d + 1),
                self.block(body, d + 1)
            ),
            S::Events {
                name,
                site,
                channel,
                shape,
                cursor,
            } => {
                let rust = self.shape(*shape).rust().to_string();
                let mut ops = [(uses_cx(cursor), self.num(cursor))];
                let lets = self.hoist(&mut ops);
                let [(_, c)] = ops;
                format!("{i}{lets}let {name} = cx.events::<{rust}>({site}, cap.{channel}, {c})?;\n")
            }
            S::SetCell(k, v) => {
                let (v, site, n) = (self.num(v), self.cell_site, self.cells);
                format!("{i}let __c = {v};\n{i}cx.set_cell({site}, {n}, {k}, __c)?;\n")
            }
            S::Try {
                body,
                catch,
                finally,
            } => {
                let r = self.temp();
                let result = format!(
                    "Result<Option<{}>, rt::Fault>",
                    self.ty(&self.result.clone())
                );
                let inner = indent(d + 1);
                // A block runs as a closure: a fault or a `return` in it leaves the closure.
                let run = |em: &mut Self, stmts: &[S]| {
                    em.tries += 1;
                    let text = em.block(stmts, d + 1);
                    em.tries -= 1;
                    let end = if always_exits(stmts) {
                        String::new()
                    } else {
                        format!("{inner}Ok(None)\n")
                    };
                    format!("(|| -> {result} {{\n{text}{end}{i}}})()")
                };
                let mut out = format!("{i}let {r} = {};\n", run(self, body));
                if let Some(c) = catch {
                    let _ = writeln!(
                        out,
                        "{i}let {r} = match {r} {{ Err(__e) => {}, __ok => __ok }};",
                        run(self, c)
                    );
                }
                out.push_str(&self.block(finally, d));
                let some = if self.tries > 0 { "Some(__v)" } else { "__v" };
                // Past a `try` that always leaves there is nothing to run.
                let on = if always_exits(std::slice::from_ref(s)) {
                    "unreachable!()"
                } else {
                    "{}"
                };
                let _ = writeln!(
                    out,
                    "{i}match {r} {{ Ok(None) => {on}, Ok(Some(__v)) => return Ok({some}), Err(__e) => return Err(__e) }}"
                );
                out
            }
            S::Rethrow => format!("{i}return Err(__e.clone());\n"),
            _ => unreachable!("written by `stmt`"),
        }
    }
}
