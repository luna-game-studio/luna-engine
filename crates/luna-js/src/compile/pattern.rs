//! Destructuring: binding patterns (in declarations, parameters, `catch` and loop heads) and
//! assignment patterns, over objects and over iterables.

use oxc_ast::ast::*;
use oxc_span::{GetSpan, Span};

use super::expr::Place;
use super::{Compiled, Compiler, Control, Resolved, utf16};
use crate::bytecode::{Op, Reg};

/// An element of a pattern: what it assigns to.
#[derive(Clone, Copy)]
pub(super) enum Elem<'a, 'b> {
    /// A binding pattern's element: a name, or a pattern inside it.
    Bind(&'b BindingPattern<'a>),
    /// An assignment pattern's target: a name, a member or a pattern inside it.
    Assign(&'b AssignmentTarget<'a>),
    /// `{ x }` in an assignment pattern.
    Name(&'b IdentifierReference<'a>),
}

/// An element's target, evaluated before its value is read.
enum Prepared {
    /// Nothing to evaluate: a binding, or a pattern.
    Nothing,
    Reference(Resolved),
    Place(Place),
}

/// A property of an object pattern: its key (whether it is computed, or the name of a
/// shorthand), what it assigns to and its default.
struct Property<'a, 'b> {
    key: Result<(&'b PropertyKey<'a>, bool), &'a str>,
    elem: Elem<'a, 'b>,
    default: Option<&'b Expression<'a>>,
}

impl<'a, 'b> Elem<'a, 'b> {
    /// The element and its default value, from a binding pattern's element.
    fn binding(pattern: &'b BindingPattern<'a>) -> (Elem<'a, 'b>, Option<&'b Expression<'a>>) {
        match pattern {
            BindingPattern::AssignmentPattern(with) => (Elem::Bind(&with.left), Some(&with.right)),
            pattern => (Elem::Bind(pattern), None),
        }
    }

    /// The element and its default value, from an assignment pattern's element.
    fn assignment(
        target: &'b AssignmentTargetMaybeDefault<'a>,
    ) -> (Elem<'a, 'b>, Option<&'b Expression<'a>>) {
        match target {
            AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(with) => {
                (Elem::Assign(&with.binding), Some(&with.init))
            }
            target => (Elem::Assign(target.to_assignment_target()), None),
        }
    }

    /// The name an anonymous function in the default value takes: the target's, when it is
    /// a name.
    fn name(self) -> Option<&'a str> {
        match self {
            Elem::Bind(BindingPattern::BindingIdentifier(identifier)) => {
                Some(identifier.name.as_str())
            }
            Elem::Assign(AssignmentTarget::AssignmentTargetIdentifier(identifier)) => {
                Some(identifier.name.as_str())
            }
            Elem::Name(identifier) => Some(identifier.name.as_str()),
            _ => None,
        }
    }

    fn span(self) -> Span {
        match self {
            Elem::Bind(pattern) => pattern.span(),
            Elem::Assign(target) => target.span(),
            Elem::Name(identifier) => identifier.span,
        }
    }
}

impl<'a> Compiler<'a, '_> {
    /// Initialises the bindings of `pattern` from the value in `value`: a declaration's, a
    /// parameter's, a `catch` parameter's or a loop head's.
    pub(super) fn bind_pattern(&mut self, pattern: &BindingPattern<'a>, value: Reg) -> Compiled {
        self.enter(pattern.span())?;
        let mark = self.f().b.top;
        let compiled = self.finish(Elem::Bind(pattern), Prepared::Nothing, None, value);
        self.f().b.top = mark;
        self.leave();
        compiled
    }

    /// Assigns the value in `value` to `target`: a name, a member or a pattern.
    pub(super) fn assign_pattern(&mut self, target: &AssignmentTarget<'a>, value: Reg) -> Compiled {
        self.enter(target.span())?;
        let mark = self.f().b.top;
        let elem = Elem::Assign(target);
        let prepared = self.prepare(elem)?;
        let compiled = self.finish(elem, prepared, None, value);
        self.f().b.top = mark;
        self.leave();
        compiled
    }

    /// Evaluates what an element assigns to before its value is read: a member's object and
    /// key, or a name's reference.
    fn prepare(&mut self, elem: Elem<'a, '_>) -> Compiled<Prepared> {
        Ok(match elem {
            // A `var` a `with` object may have: its object is found before the value.
            Elem::Bind(BindingPattern::BindingIdentifier(identifier))
                if !self.dynamic.is_empty() =>
            {
                match self.binding(identifier) {
                    (_, binding) if binding.found.is_some() => Prepared::Reference(binding),
                    _ => Prepared::Nothing,
                }
            }
            Elem::Bind(_) => Prepared::Nothing,
            Elem::Name(identifier) => Prepared::Reference(self.reference(identifier)),
            Elem::Assign(AssignmentTarget::AssignmentTargetIdentifier(identifier)) => {
                Prepared::Reference(self.reference(identifier))
            }
            Elem::Assign(target) => match target.as_member_expression() {
                Some(member) => Prepared::Place(self.target_place(member, false)?),
                None if target.as_simple_assignment_target().is_some() => {
                    return self.unsupported("this assignment target", target.span());
                }
                None => Prepared::Nothing,
            },
        })
    }

    /// Gives an element the value in `value`, or its default when that is `undefined`.
    /// `value` is the element's own register, which the default may take.
    fn finish(
        &mut self,
        elem: Elem<'a, '_>,
        prepared: Prepared,
        default: Option<&Expression<'a>>,
        value: Reg,
    ) -> Compiled {
        if let Some(default) = default {
            let given = self.label();
            self.jump(Op::JumpIfNotUndefined, Some(value), given);
            let name = elem.name().map(utf16).unwrap_or_default();
            self.named(default, &name, value)?;
            self.bind(given);
        }
        self.position(elem.span());
        match (elem, prepared) {
            (_, Prepared::Reference(binding)) => self.write(binding, value),
            (_, Prepared::Place(place)) => self.set(place, value),
            (Elem::Bind(BindingPattern::BindingIdentifier(identifier)), _) => {
                let (symbol, binding) = self.binding(identifier);
                self.initialize(symbol, binding, value);
            }
            (Elem::Bind(BindingPattern::ObjectPattern(pattern)), _) => {
                let properties = pattern.properties.iter().map(|property| {
                    let (elem, default) = Elem::binding(&property.value);
                    Property {
                        key: Ok((&property.key, property.computed)),
                        elem,
                        default,
                    }
                });
                let properties: Vec<Property> = properties.collect();
                let rest = pattern.rest.as_ref().map(|rest| Elem::Bind(&rest.argument));
                self.object_pattern(&properties, rest, value)?;
            }
            (Elem::Bind(BindingPattern::ArrayPattern(pattern)), _) => {
                let elements: Vec<_> = pattern
                    .elements
                    .iter()
                    .map(|element| element.as_ref().map(Elem::binding))
                    .collect();
                let rest = pattern.rest.as_ref().map(|rest| Elem::Bind(&rest.argument));
                self.array_pattern(&elements, rest, value, pattern.span)?;
            }
            (Elem::Bind(BindingPattern::AssignmentPattern(with)), _) => {
                let (elem, default) = (Elem::Bind(&with.left), Some(&with.right));
                self.finish(elem, Prepared::Nothing, default, value)?;
            }
            (Elem::Assign(AssignmentTarget::ObjectAssignmentTarget(pattern)), _) => {
                let properties = pattern.properties.iter().map(|property| match property {
                    AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(shorthand) => {
                        Property {
                            key: Err(shorthand.binding.name.as_str()),
                            elem: Elem::Name(&shorthand.binding),
                            default: shorthand.init.as_ref(),
                        }
                    }
                    AssignmentTargetProperty::AssignmentTargetPropertyProperty(property) => {
                        let (elem, default) = Elem::assignment(&property.binding);
                        Property {
                            key: Ok((&property.name, property.computed)),
                            elem,
                            default,
                        }
                    }
                });
                let properties: Vec<Property> = properties.collect();
                let rest = pattern.rest.as_ref().map(|rest| Elem::Assign(&rest.target));
                self.object_pattern(&properties, rest, value)?;
            }
            (Elem::Assign(AssignmentTarget::ArrayAssignmentTarget(pattern)), _) => {
                let elements: Vec<_> = pattern
                    .elements
                    .iter()
                    .map(|element| element.as_ref().map(Elem::assignment))
                    .collect();
                let rest = pattern.rest.as_ref().map(|rest| Elem::Assign(&rest.target));
                self.array_pattern(&elements, rest, value, pattern.span)?;
            }
            (elem, Prepared::Nothing) => {
                return self.unsupported("this assignment target", elem.span());
            }
        }
        Ok(())
    }

    /// `{ a, b: [c], [k]: d = 1, ...rest }`: each property read from the value in `value`.
    fn object_pattern(
        &mut self,
        properties: &[Property<'a, '_>],
        rest: Option<Elem<'a, '_>>,
        value: Reg,
    ) -> Compiled {
        self.emit(Op::CheckObjectCoercible, &[value]);
        // With a rest element, the keys read are kept in registers that follow each other:
        // the rest leaves them out.
        let keys = match rest {
            Some(_) => {
                let first = self.f().b.top;
                (0..properties.len()).for_each(|_| _ = self.temp());
                Some(first)
            }
            None => None,
        };
        for (index, property) in properties.iter().enumerate() {
            let mark = self.f().b.top;
            let kept = keys.map(|first| first + index as u32);
            let literal = match property.key {
                Ok((key, computed)) => self.literal_key(key, computed)?,
                Err(name) => Some(utf16(name)),
            };
            let place = match literal {
                Some(name) => {
                    if let Some(kept) = kept {
                        self.load_string(&name, kept);
                    }
                    Place::Field(value, self.name_const_utf16(&name))
                }
                None => {
                    let key = match kept {
                        Some(kept) => kept,
                        None => self.temp(),
                    };
                    let Ok((expression, _)) = property.key else {
                        unreachable!("a shorthand's key is a name");
                    };
                    self.expr(expression.to_expression(), key)?;
                    self.emit(Op::ToPropertyKey, &[key, key]);
                    Place::Elem(value, key)
                }
            };
            let prepared = self.prepare(property.elem)?;
            let element = self.temp();
            self.position(property.elem.span());
            self.get(place, element);
            self.finish(property.elem, prepared, property.default, element)?;
            self.f().b.top = mark;
        }
        if let (Some(rest), Some(first)) = (rest, keys) {
            let prepared = self.prepare(rest)?;
            let object = self.temp();
            self.emit(Op::NewObject, &[object]);
            let count = properties.len() as u32;
            self.emit(Op::CopyDataProperties, &[object, value, first, count]);
            self.finish(rest, prepared, None, object)?;
        }
        Ok(())
    }

    /// `[a, , [b], c = 1, ...rest]`: each element the next value of the iterator of the
    /// value in `value`. The iterator is closed when the pattern is done with it before it
    /// is, and when an element throws.
    fn array_pattern(
        &mut self,
        elements: &[Option<(Elem<'a, '_>, Option<&Expression<'a>>)>],
        rest: Option<Elem<'a, '_>>,
        value: Reg,
        span: Span,
    ) -> Compiled {
        let record = self.temp();
        let (_, _, exception) = (self.temp(), self.temp(), self.temp());
        self.position(span);
        self.emit(Op::GetIterator, &[record, value]);
        let (start, end, done) = (self.label(), self.label(), self.label());
        self.bind(start);
        self.f().control.push(Control::Iterator(record));
        for element in elements {
            let mark = self.f().b.top;
            match element {
                None => {
                    let hole = self.temp();
                    self.emit(Op::IteratorStep, &[hole, record]);
                }
                Some((elem, default)) => {
                    let prepared = self.prepare(*elem)?;
                    let element = self.temp();
                    self.position(elem.span());
                    self.emit(Op::IteratorStep, &[element, record]);
                    self.finish(*elem, prepared, *default, element)?;
                }
            }
            self.f().b.top = mark;
        }
        if let Some(rest) = rest {
            let prepared = self.prepare(rest)?;
            let array = self.temp();
            self.position(rest.span());
            self.emit(Op::IteratorRest, &[array, record]);
            self.finish(rest, prepared, None, array)?;
        }
        self.f().control.pop();
        self.bind(end);
        self.position(span);
        self.emit(Op::IteratorClose, &[record]);
        self.jump(Op::Jump, None, done);
        let thrown = self.label();
        self.bind(thrown);
        self.f().b.handler(start, end, thrown, exception);
        self.emit(Op::IteratorCloseQuietly, &[record]);
        self.emit(Op::Rethrow, &[exception]);
        self.bind(done);
        Ok(())
    }
}
