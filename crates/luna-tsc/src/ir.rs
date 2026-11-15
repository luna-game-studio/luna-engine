//! The typed IR: per compiled function, its parameters, captures and statements, every value
//! with its type and every fallible operation with its site. Evaluation order is the order of
//! the tree: operands left to right, statements in sequence.

use std::collections::BTreeMap;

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
}

impl Ty {
    pub const NUM: Ty = Ty::Num(N::Num);

    pub fn is_num(&self) -> bool {
        matches!(self, Ty::Num(_))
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
}

impl Shape {
    pub fn rust(&self) -> &str {
        match self {
            Shape::Layout { rust, .. } | Shape::Value { rust, .. } => rust,
        }
    }

    pub fn names(&self) -> Vec<&str> {
        match self {
            Shape::Layout { layout, .. } => layout.fields.iter().map(|f| f.name.as_str()).collect(),
            Shape::Value { fields, .. } => fields.iter().map(|(n, _)| n.as_str()).collect(),
        }
    }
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
    },
    /// An interpreted function through the trampoline; its result is not used.
    Script {
        id: u32,
        args: Vec<Expr>,
        site: u32,
    },
    /// Component `handle` of `entity` (`chunk.get`, `cx.registry.get`): an optional record.
    Get {
        site: u32,
        entity: Box<Expr>,
        handle: String,
        shape: usize,
    },
    /// Entry `entry` of the API table behind captured wrapper `api`, with its input record.
    Api {
        site: u32,
        api: String,
        entry: u32,
        input: Box<Expr>,
    },
    /// `commands.spawn([[H, values], …])`: the reserved entity.
    Spawn {
        site: u32,
        parts: Vec<(String, Expr)>,
    },
    /// The inner value held as the expression's type: a number widened to `num` or narrowed
    /// as a typed array stores it.
    Conv(Box<Expr>),
    /// A record literal: each given field's values in source order (one per element).
    Record {
        shape: usize,
        fields: Vec<(usize, Vec<Expr>)>,
        base: Base,
    },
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
    /// A TypeScript line, written as a comment above its statements.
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
    /// Its locals' types, for tests.
    pub locals: BTreeMap<String, String>,
    /// The component (false) and channel (true) layouts it uses by handle.
    pub handles: Vec<(Layout, bool)>,
    /// The enums it and the functions it calls read.
    pub(crate) enums: Vec<Enum>,
}

/// Whether control never reaches past `stmts`.
pub fn always_exits(stmts: &[S]) -> bool {
    stmts.iter().any(|s| match s {
        S::Return(_) | S::Throw { .. } | S::Break(_) | S::Continue(_) => true,
        S::Block(b) => always_exits(b),
        S::If { then, els, .. } => always_exits(then) && always_exits(els),
        _ => false,
    })
}
