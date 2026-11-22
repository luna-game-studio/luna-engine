//! The typed IR: per compiled function, its parameters, captures and statements, every value
//! with its type and every fallible operation with its site. Evaluation order is the order of
//! the tree: operands left to right, statements in sequence.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use crate::decl::Layout;

/// What luna proved about a number beyond its being a double.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum N {
    /// Any number: `f64`.
    Num,
    /// An integer of magnitude at most the bound, which is below 2^53: `f64`.
    Int53(f64),
    /// A row of the chunk, from 0 below its length: `usize`.
    Index,
    /// The result of a bit operator: `i32`, or `u32` for `>>>`.
    I32,
    U32,
    /// `Math.fround`'s result or an `f32` field: `f32`.
    F32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    Num(N),
    Bool,
    /// A record of the module's shape `n`, by value.
    Rec(usize),
    /// `T | undefined`.
    Opt(Box<Ty>),
    Void,
    /// A record of the module's object shape `n` in the call's heap: a reference.
    Obj(usize),
    /// An array of one element type in the call's heap. An array of `Opt` may have holes.
    Arr(Box<Ty>),
    /// A `Map` in the call's heap.
    Map(Box<Ty>, Box<Ty>),
    /// The element type of an array or map made empty, known from its first use.
    Var(Var),
}

/// A type not known yet. Every copy of it learns the type when one does.
#[derive(Clone, Debug, Default)]
pub struct Var(Rc<RefCell<Option<Ty>>>);

impl Var {
    pub(crate) fn get(&self) -> Option<Ty> {
        self.0.borrow().clone()
    }

    pub(crate) fn set(&self, ty: Ty) {
        *self.0.borrow_mut() = Some(ty);
    }
}

impl PartialEq for Var {
    fn eq(&self, other: &Var) -> bool {
        Rc::ptr_eq(&self.0, &other.0) || (self.get().is_some() && self.get() == other.get())
    }
}

impl Ty {
    pub const NUM: Ty = Ty::Num(N::Num);

    pub fn is_num(&self) -> bool {
        matches!(self, Ty::Num(_))
    }

    /// The type with every variable that is known replaced by what it is.
    pub fn real(&self) -> Ty {
        match self {
            Ty::Var(v) => v.get().map_or_else(|| self.clone(), |t| t.real()),
            Ty::Opt(t) => Ty::Opt(Box::new(t.real())),
            Ty::Arr(t) => Ty::Arr(Box::new(t.real())),
            Ty::Map(k, v) => Ty::Map(Box::new(k.real()), Box::new(v.real())),
            t => t.clone(),
        }
    }

    /// Whether a variable in it is not known.
    pub(crate) fn unknown(&self) -> bool {
        match self.real() {
            Ty::Var(_) => true,
            Ty::Opt(t) | Ty::Arr(t) => t.unknown(),
            Ty::Map(k, v) => k.unknown() || v.unknown(),
            _ => false,
        }
    }

    /// Whether it is a reference into the call's heap.
    pub(crate) fn heap(&self) -> bool {
        matches!(self, Ty::Obj(_) | Ty::Arr(_) | Ty::Map(..))
    }

    /// The type an array, a map or an object's field holds a value of this type as: a number
    /// as a double, since any number may be stored there later.
    pub(crate) fn stored(&self) -> Ty {
        match self.real() {
            Ty::Num(_) => Ty::NUM,
            Ty::Opt(t) => Ty::Opt(Box::new(t.stored())),
            t => t,
        }
    }
}

/// A record's shape.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// A layout the host reads or writes: a `repr(C)` struct of the layout's bytes.
    Layout { rust: String, layout: Layout },
    /// A record of values: a handler's arguments or result, a helper's record.
    Value {
        rust: String,
        fields: Vec<(String, Ty)>,
    },
    /// A record in the call's heap, which names share: each field a cell of a stored type.
    Object {
        rust: String,
        fields: Vec<(String, Ty)>,
    },
}

impl Shape {
    pub fn rust(&self) -> &str {
        match self {
            Shape::Layout { rust, .. } | Shape::Value { rust, .. } | Shape::Object { rust, .. } => {
                rust
            }
        }
    }

    pub fn names(&self) -> Vec<&str> {
        match self {
            Shape::Layout { layout, .. } => layout.fields.iter().map(|f| f.name.as_str()).collect(),
            Shape::Value { fields, .. } | Shape::Object { fields, .. } => {
                fields.iter().map(|(n, _)| n.as_str()).collect()
            }
        }
    }
}

/// An operation of an array or a map, on its receiver and arguments.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Method {
    /// `a.length`.
    Len,
    /// `a[k]`: `T | undefined`.
    Index,
    /// `a.push(x)`: the new length.
    Push,
    /// `a.pop()`: `T | undefined`.
    Pop,
    /// `a.slice(start[, end])`.
    Slice,
    /// `a.splice(start[, count, …items])`: the removed elements.
    Splice,
    /// `a.indexOf(x[, from])`.
    IndexOf,
    /// `a.includes(x[, from])`.
    Includes,
    /// `a.fill(x[, start[, end]])`: the array.
    Fill,
    /// `m.get(k)`: `V | undefined`.
    MapGet,
    MapHas,
    MapDelete,
    /// `m.set(k, v)`: the map.
    MapSet,
    /// `m.size`.
    MapSize,
}

/// What a header accessor of an events view reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Head {
    Seq,
    Step,
    Resimulating,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arith {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bits {
    Or,
    And,
    Xor,
    Shl,
    Shr,
    /// `>>>`: a `u32` result.
    UShr,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// Where a record literal's fields not given come from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Base {
    /// The layout's defaults (sends, spawns, inserts).
    Default,
    /// Zeros (API inputs and outputs).
    Zero,
    /// Every field is given (a value record).
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    pub ty: Ty,
    pub e: E,
}

#[derive(Clone, Debug, PartialEq)]
pub enum E {
    Num(f64),
    Bool(bool),
    Undefined,
    Local(String),
    Cap(String),
    Neg(Box<Expr>),
    /// `!x`: whether `x` is falsy.
    Not(Box<Expr>),
    /// Whether `x` is truthy.
    Truthy(Box<Expr>),
    /// In `f32` when the expression's type is `F32`, else in `f64`.
    Arith(Arith, Box<Expr>, Box<Expr>),
    Bits(Bits, Box<Expr>, Box<Expr>),
    BitNot(Box<Expr>),
    Cmp(Cmp, Box<Expr>, Box<Expr>),
    /// `a && b` (true) or `a || b` (false) of booleans.
    Logic(bool, Box<Expr>, Box<Expr>),
    /// `a || b` (true) or `a && b` (false) of numbers: `a` if it is truthy (falsy), else `b`.
    Pick(bool, Box<Expr>, Box<Expr>),
    /// `a ?? b` of an optional `a`.
    Coalesce(Box<Expr>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    /// Field `n` of a record.
    Field(Box<Expr>, usize),
    /// `a?.f`: field `n` of an optional record.
    OptField(Box<Expr>, usize),
    /// Whether an optional value is undefined.
    IsNone(Box<Expr>),
    /// Element `elem` of field `field` of the row's record in the column of query term `term`.
    Column {
        term: usize,
        field: usize,
        elem: u32,
        row: Box<Expr>,
    },
    Len,
    Dt,
    Step,
    /// `chunk.entity(row)`.
    EntityAt(Box<Expr>),
    /// `Math.<name>(args)`, `Number.isInteger(x)`.
    Math(&'static str, Vec<Expr>),
    /// `Math.fround(x)` of an `f64`.
    Fround(Box<Expr>),
    /// A compiled function's typed entry, with its captures from the caller's.
    Call {
        f: usize,
        args: Vec<Expr>,
        caps: Vec<String>,
        site: Option<u32>,
    },
    /// Public function `f` of the module's Rust part, a Rust call.
    Rust {
        f: usize,
        args: Vec<Expr>,
    },
    /// An interpreted function through the trampoline; its result is not used.
    Script {
        id: u32,
        args: Vec<Expr>,
        site: u32,
    },
    /// Component `handle` of `entity` (`chunk.get`, `cx.get`): an optional record.
    Get {
        site: u32,
        entity: Box<Expr>,
        handle: String,
        shape: usize,
    },
    /// Whether an entity holds the tag named `tag`.
    HasTag {
        site: u32,
        entity: Box<Expr>,
        tag: String,
    },
    /// Entry `entry` of the API table behind captured wrapper `api`, with its input record.
    Api {
        site: u32,
        api: String,
        entry: u32,
        input: Box<Expr>,
    },
    /// `spawn([[H, values], …])` reserves an entity.
    Spawn {
        site: u32,
        parts: Vec<(String, Expr)>,
    },
    /// The inner value held as the expression's type: a number widened to `num` or narrowed
    /// as a typed array stores it.
    Conv(Box<Expr>),
    /// A record literal: each given field's values in source order (one per element). An
    /// element of an array field may be optional: `undefined` is stored as the runtime's
    /// encoder stores it.
    Record {
        shape: usize,
        fields: Vec<(usize, Vec<Expr>)>,
        base: Base,
    },

    // ---- records, arrays and maps of the call's heap ----
    /// `{ let name = value; body }`: `value` evaluated once, before `body`.
    With {
        name: String,
        value: Box<Expr>,
        body: Box<Expr>,
    },
    /// A new object of object shape `shape`: its fields' values by field, in source order.
    Object {
        shape: usize,
        fields: Vec<(usize, Expr)>,
    },
    /// A record by value, or an optional one, as a new object of the heap: each field read as
    /// a script reads it, an array field as a new array.
    ToObj(Box<Expr>),
    /// Array field `n` of a record by value, as a new array.
    FieldArray(Box<Expr>, usize),
    /// `[a, b, …]`.
    Array(Vec<Expr>),
    /// `new Array(len).fill(value)`.
    Filled {
        site: u32,
        len: Box<Expr>,
        value: Box<Expr>,
    },
    /// `new Map()`.
    NewMap,
    /// An operation of an array or map `recv` with `args`; `site` where it may fail.
    Method {
        op: Method,
        recv: Box<Expr>,
        args: Vec<Expr>,
        site: u32,
    },
    /// `ev.len` of the events view held in local `name`.
    EvLen(String),
    /// `ev.next`.
    EvNext(String),
    /// `ev.seq(row)`, `ev.step(row)` or `ev.resimulating(row)`.
    EvHead(String, Head, Box<Expr>),
    /// Element `elem` of field `field` of event `row`'s record, of layout shape `shape`.
    EvField {
        name: String,
        shape: usize,
        field: usize,
        elem: u32,
        row: Box<Expr>,
    },
    /// Module cell `n`.
    Cell(usize),
}

impl Expr {
    pub fn new(ty: Ty, e: E) -> Expr {
        Expr { ty, e }
    }

    pub fn num(v: f64) -> Expr {
        let ty = if v.fract() == 0.0
            && v.abs() < 9007199254740992.0
            && !(v == 0.0 && v.is_sign_negative())
        {
            Ty::Num(N::Int53(v.abs()))
        } else {
            Ty::NUM
        };
        Expr::new(ty, E::Num(v))
    }
}

/// What a `throw` constructs.
#[derive(Clone, Debug, PartialEq)]
pub enum Thrown {
    /// `Error`, `RangeError` or `TypeError`.
    Error(&'static str),
    /// `Status` with a status name.
    Status(String),
}

/// A piece of a message string.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Text(String),
    Value(Expr),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Insert {
        entity: Expr,
        handle: String,
        record: Expr,
        /// A partial update when provided, with the destination field indices.
        fields: Option<Vec<usize>>,
    },
    Remove {
        entity: Expr,
        handle: String,
    },
    Despawn(Expr),
    Attach {
        child: Expr,
        parent: Expr,
    },
    Detach(Expr),
}

#[derive(Clone, Debug, PartialEq)]
pub enum S {
    /// A JavaScript line, written as a comment above its statements.
    Line(String),
    Let {
        name: String,
        ty: Ty,
        init: Expr,
        mutable: bool,
    },
    Set {
        name: String,
        value: Expr,
    },
    /// A view's setter: the value stored as a typed array stores it; `mark` for a marked view.
    Store {
        term: usize,
        field: usize,
        elem: u32,
        row: Expr,
        value: Expr,
        mark: Option<u32>,
    },
    Eval(Expr),
    If {
        cond: Expr,
        then: Vec<S>,
        els: Vec<S>,
    },
    /// `for (let var = 0; var < chunk.len; var++)`.
    Rows {
        var: String,
        label: String,
        body: Vec<S>,
    },
    /// A loop: `cond` tested before the body (or after it, `post`), then `update`. `cont` is the
    /// block a `continue` leaves when the loop has an update or a post test.
    Loop {
        label: String,
        cont: Option<String>,
        cond: Expr,
        post: bool,
        body: Vec<S>,
        update: Vec<S>,
    },
    Break(String),
    Continue(String),
    Return(Option<Expr>),
    Throw {
        site: u32,
        thrown: Thrown,
        message: Vec<Part>,
    },
    /// `if (!name) <els>` where `els` leaves: `name` is defined after it, and `truthy` of it
    /// holds when there is one.
    Narrow {
        name: String,
        truthy: Option<Expr>,
        els: Vec<S>,
    },
    Command {
        site: u32,
        cmd: Cmd,
    },
    Send {
        site: u32,
        channel: String,
        record: Expr,
    },
    Block(Vec<S>),

    // ---- records, arrays and maps of the call's heap ----
    /// `obj.field = value`.
    SetField {
        obj: Expr,
        field: usize,
        value: Expr,
    },
    /// `arr[index] = value`: within the array when `grow` is none, else growing it at that
    /// site.
    SetIndex {
        arr: Expr,
        index: Expr,
        value: Expr,
        grow: Option<u32>,
    },
    /// `for (const var of array)`: the elements from the first, while the array has more.
    ForOf {
        var: String,
        array: Expr,
        label: String,
        body: Vec<S>,
    },
    /// `for (const [key, value] of map)`: the entries in insertion order.
    ForMap {
        key: String,
        value: String,
        map: Expr,
        label: String,
        body: Vec<S>,
    },
    /// `for (let var = 0; var < ev.len; var++)` over the events view held in local `events`:
    /// `var` is a row of it.
    Count {
        var: String,
        events: String,
        label: String,
        body: Vec<S>,
    },
    /// `const name = chunk.events(channel, cursor)`: the events of layout shape `shape`.
    Events {
        name: String,
        site: u32,
        channel: String,
        shape: usize,
        cursor: Expr,
    },
    /// Module cell `n` = `value`.
    SetCell(usize, Expr),
    /// `try { body } catch { catch } finally { finally }`.
    Try {
        body: Vec<S>,
        catch: Option<Vec<S>>,
        finally: Vec<S>,
    },
    /// `throw e` of the error the `catch` around it caught.
    Rethrow,
}

/// What a compiled function is to the host.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    System,
    Handler,
    ApiEntry,
    Helper,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::System => "system",
            Kind::Handler => "handler",
            Kind::ApiEntry => "api_entry",
            Kind::Helper => "helper",
        }
    }
}

/// A parameter of a compiled function after the call (and chunk) every function takes.
#[derive(Clone, Debug, PartialEq)]
pub enum Param {
    /// The context of the call.
    Cx,
    Value(String, Ty),
}

/// The type a capture crosses as.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Capture {
    Num,
    Entity,
    Bool,
    /// A component, channel or API handle: its id.
    Handle,
}

/// An enum a function was compiled against: the file that declares it, its variable there,
/// and its members' values, which are written where the function, or one it calls, reads them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Enum {
    pub(crate) file: String,
    pub(crate) name: String,
    pub(crate) members: Vec<(String, f64)>,
}

#[derive(Clone, Debug)]
pub struct Function {
    pub key: String,
    pub kind: Kind,
    pub params: Vec<Param>,
    pub captures: Vec<(String, Capture)>,
    pub result: Ty,
    pub body: Vec<S>,
    /// The query terms it takes a column of: term, shape, written.
    pub columns: Vec<(usize, usize, bool)>,
    /// The site of reading the chunk's clock, when it reads `dt` or `step`.
    pub time: Option<u32>,
    /// The site of reading its captures.
    pub entry_site: u32,
    pub recursive: bool,
    /// Its locals' types, for tests.
    pub locals: BTreeMap<String, String>,
    /// The component (false) and channel (true) layouts it uses by handle.
    pub handles: Vec<(Layout, bool)>,
    /// The site of taking the module's cells and the cells it reads or writes, when it uses
    /// one.
    pub cells: Option<(u32, Vec<usize>)>,
    /// The enums it and the functions it calls read.
    pub(crate) enums: Vec<Enum>,
}

/// Whether control never reaches past `stmts`.
pub fn always_exits(stmts: &[S]) -> bool {
    stmts.iter().any(|s| match s {
        S::Return(_) | S::Throw { .. } | S::Rethrow | S::Break(_) | S::Continue(_) => true,
        S::Block(b) => always_exits(b),
        // A `catch` takes what its block throws; a `finally` that leaves, leaves for all.
        S::Try {
            body,
            catch,
            finally,
        } => {
            always_exits(finally)
                || (always_exits(body) && catch.as_ref().is_none_or(|c| always_exits(c)))
        }
        S::If { then, els, .. } => always_exits(then) && always_exits(els),
        _ => false,
    })
}
