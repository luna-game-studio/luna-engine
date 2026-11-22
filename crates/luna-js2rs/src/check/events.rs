//! Typing `chunk.events`: the events a system reads from a channel, their headers and their
//! records' fields.

use super::*;
use crate::ir::Head;

impl<'c, 'a> Fx<'c, 'a> {
    /// `const <name> = chunk.events(Channel[, cursor])`: the statement that reads the events,
    /// and what the name is from there on.
    pub(super) fn events_decl(
        &mut self,
        sym: SymbolId,
        name: &str,
        init: &'a Expression<'a>,
    ) -> R<Option<(S, Obj)>> {
        let Expression::CallExpression(c) = strip(init) else {
            return Ok(None);
        };
        let Expression::StaticMemberExpression(m) = &c.callee else {
            return Ok(None);
        };
        let chunk = matches!(&m.object, Expression::Identifier(o) if matches!(self.local(o), Some(Bind::Obj(Obj::Chunk))));
        if !chunk || m.property.name != "events" || c.optional {
            return Ok(None);
        }
        let args = self.args(c)?;
        let (channel, cursor) = match args.as_slice() {
            [channel] => (*channel, Expr::num(0.0)),
            [channel, cursor] => (*channel, self.number(cursor)?),
            _ => return construct("calls `chunk.events` with other than a channel and a cursor"),
        };
        let Some(Obj::Handle {
            layout,
            channel: true,
            cap,
        }) = self.value(channel)?.obj()
        else {
            return construct("reads the events of something that is not a channel");
        };
        let handle = self.capture_handle(cap, &layout.name)?;
        self.uses(&layout, true);
        let shape = self.layout_shape(&layout);
        let site = self.site(c.span.start);
        let rust = local(name);
        let read = S::Events {
            name: rust.clone(),
            site,
            channel: handle,
            shape,
            cursor,
        };
        Ok(Some((read, Obj::Events { sym, rust, shape })))
    }

    /// `events.len` and `events.next`.
    pub(super) fn events_member(&mut self, rust: &str, p: &str) -> R<Expr> {
        match p {
            "len" => Ok(Expr::new(
                Ty::Num(N::Int53(4294967296.0)),
                E::EvLen(rust.to_string()),
            )),
            "next" => Ok(Expr::new(Ty::NUM, E::EvNext(rust.to_string()))),
            _ => construct(format!("reads `.{p}` of a channel's events")),
        }
    }

    /// `events.seq(i)`, `events.step(i)`, `events.resimulating(i)` and the record's field
    /// accessors, `events.field(i[, k])`, where `i` counts the events in a loop.
    pub(super) fn events_call(
        &mut self,
        events: SymbolId,
        rust: &str,
        shape: usize,
        p: &str,
        args: &[&'a Expression<'a>],
    ) -> R<Expr> {
        let Shape::Layout { layout, .. } = self.shape(shape).clone() else {
            unreachable!("a channel's shape is its layout")
        };
        let Some(first) = args.first() else {
            return construct(format!("reads `{p}` of an event without saying which"));
        };
        let counted = match strip(first) {
            Expression::Identifier(id) => {
                (self.symbol(id)).is_some_and(|s| self.event_rows.get(&s) == Some(&events))
            }
            _ => false,
        };
        if !counted {
            return why(
                Reason::Unsound,
                format!(
                    "reads an event of `{}` at {} that luna cannot prove was read",
                    layout.name,
                    self.at(first.span())
                ),
            );
        }
        let row = Box::new(self.expr(first)?);
        let head = match p {
            "seq" => Some((Head::Seq, Ty::NUM)),
            "step" => Some((Head::Step, Ty::NUM)),
            "resimulating" => Some((Head::Resimulating, Ty::Bool)),
            _ => None,
        };
        if let Some((head, ty)) = head {
            if args.len() != 1 {
                return construct(format!("reads `{p}` with arguments it does not take"));
            }
            return Ok(Expr::new(ty, E::EvHead(rust.to_string(), head, row)));
        }
        // The events' own `len`, `next` and `payload` hide a field of the record of that name.
        let field = layout
            .field(p)
            .filter(|_| !matches!(p, "len" | "next" | "payload"));
        let Some(field) = field else {
            return construct(format!("calls `.{p}` of the events of `{}`", layout.name));
        };
        let f = layout.fields[field].clone();
        if f.symbol {
            return construct(format!("reads a Symbol name from `{}`", layout.name));
        }
        let elem = match (f.count, args) {
            (1, [_]) => 0,
            (n, [_, k]) if n > 1 => self.element(k, f.count)?,
            _ => return construct(format!("reads `{p}` with arguments it does not take")),
        };
        let ty = read_type(f.kind).ok_or_else(|| Why {
            reason: Reason::Construct,
            detail: format!("reads 64-bit field `{}`, which holds a BigInt", f.name),
        })?;
        Ok(Expr::new(
            ty,
            E::EvField {
                name: rust.to_string(),
                shape,
                field,
                elem,
                row,
            },
        ))
    }
}
