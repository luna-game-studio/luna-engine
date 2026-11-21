//! Typing `try`: a block whose faults a `catch` takes, and a `finally` that runs on every
//! way out. What a `catch` caught is never a value: its binding may be left unused or thrown
//! again, and anything else runs interpreted.

use super::*;

/// A `try` block or a `catch` clause around the statement being typed.
pub(super) struct Try {
    /// How many loops were open where it starts: a `break` or `continue` to one of those
    /// would leave it.
    loops: usize,
    /// A `catch` clause, with its binding if it has one.
    catch: Option<Option<SymbolId>>,
}

impl<'c, 'a> Fx<'c, 'a> {
    pub(super) fn try_stmt(&mut self, t: &'a TryStatement<'a>) -> R<Vec<S>> {
        let body = self.guarded(None, &t.block.body)?;
        let catch = match &t.handler {
            None => None,
            Some(h) => {
                let caught = match h.param.as_ref().map(|p| &p.pattern) {
                    None => None,
                    Some(BindingPattern::BindingIdentifier(id)) => {
                        let sym = id.symbol_id.get().expect("bound");
                        self.env.insert(sym, Bind::Obj(Obj::Caught));
                        Some(sym)
                    }
                    Some(_) => return construct("destructures what a `catch` caught"),
                };
                Some(self.guarded(Some(caught), &h.body.body)?)
            }
        };
        let finally = match &t.finalizer {
            Some(f) => self.block(&f.body)?,
            None => Vec::new(),
        };
        Ok(vec![S::Try {
            body,
            catch,
            finally,
        }])
    }

    /// The statements of a `try` block, or of a `catch` clause with its binding.
    fn guarded(
        &mut self,
        catch: Option<Option<SymbolId>>,
        stmts: &'a [Statement<'a>],
    ) -> R<Vec<S>> {
        self.tries.push(Try {
            loops: self.loops.len(),
            catch,
        });
        let block = self.block(stmts);
        self.tries.pop();
        block
    }

    /// `throw e` of what the `catch` clause right around it caught.
    pub(super) fn rethrow(&mut self, arg: &'a Expression<'a>) -> R<Option<Vec<S>>> {
        let Expression::Identifier(id) = strip(arg) else {
            return Ok(None);
        };
        if !matches!(self.local(id), Some(Bind::Obj(Obj::Caught))) {
            return Ok(None);
        }
        let innermost = self.tries.iter().rev().find_map(|t| t.catch);
        if innermost.flatten() != self.symbol(id) {
            return construct("throws again what an outer `catch` caught");
        }
        Ok(Some(vec![S::Rethrow]))
    }

    /// Whether a `break` or `continue` to the loop at `index` of the open loops stays inside
    /// the `try` blocks and `catch` clauses around it.
    pub(super) fn stays(&self, index: usize) -> bool {
        self.tries.last().is_none_or(|t| index >= t.loops)
    }
}
