//! Reading a stream: the class declarations it contains are matched against the attribute
//! tables, every object is read into [`Fields`], then the main object is built and references
//! are resolved on the way.

use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::rc::Rc;

use super::{
    ClassDecl, DataType, Fields, Kind, Object, ObjectStreamError, OsObject, Result, TypeDecl,
    Value, binary::BinaryIn, class_decl, text::TextIn,
};

/// A source of stream tokens.
pub(super) trait Input {
    /// The next control code or type; `None` at the end of the stream or for an unknown token.
    fn data_type(&mut self) -> Option<DataType>;
    fn name(&mut self) -> Result<String>;
    fn identifier(&mut self) -> Result<u32>;
    fn count(&mut self) -> Result<u32>;
    fn primitive(&mut self, t: DataType) -> Result<Value>;
    /// Bytes not read yet.
    fn remaining(&self) -> usize;
}

pub(super) fn eof<T>() -> Result<T> {
    Err(ObjectStreamError::new("Unexpected end of stream"))
}

/// `x` when it is finite: settings hold no infinities or NaNs.
pub(super) fn finite<T>(x: T, is_finite: fn(T) -> bool) -> Result<T>
where
    T: Copy,
{
    if is_finite(x) {
        Ok(x)
    } else {
        Err(ObjectStreamError::new("Non-finite float"))
    }
}

/// An attribute as the stream declares it, and the type it is read as (`None`: skipped).
struct StreamAttribute {
    name: String,
    depth: u32,
    data_type: DataType,
    class: String,
    target: Option<TypeDecl>,
}

struct StreamClass {
    local: Option<&'static ClassDecl>,
    attributes: Vec<StreamAttribute>,
}

struct Parser<'a> {
    input: Box<dyn Input + 'a>,
    classes: HashMap<String, StreamClass>,
}

/// Opens a stream by its header ("TOS 1.00" or "BOS 1.00").
fn open(data: &[u8]) -> Result<Box<dyn Input + '_>> {
    let h = data
        .get(..8)
        .ok_or_else(|| ObjectStreamError::new("Not an object stream"))?;
    let digit = |c: u8| c.is_ascii_digit();
    if !(matches!(h[0], b'B' | b'T')
        && &h[1..3] == b"OS"
        && (h[3] == b' ' || digit(h[3]))
        && digit(h[4])
        && h[5] == b'.'
        && digit(h[6])
        && digit(h[7]))
    {
        return Err(ObjectStreamError::new("Not an object stream"));
    }
    let number = |s: &[u8]| -> u32 {
        s.iter()
            .filter(|c| c.is_ascii_digit())
            .fold(0, |n, c| n * 10 + u32::from(c - b'0'))
    };
    let (version, revision) = (number(&h[3..5]), number(&h[6..8]));
    if (version, revision) != (1, 0) {
        return Err(ObjectStreamError::new(format!(
            "Object stream version {version}.{revision:02} (expected 1.00)"
        )));
    }
    let rest = &data[8..];
    Ok(if h[0] == b'T' {
        Box::new(TextIn::new(rest))
    } else {
        Box::new(BinaryIn::new(rest))
    })
}

pub(super) fn read_object<T: OsObject>(data: &[u8]) -> Result<T> {
    let mut parser = Parser {
        input: open(data)?,
        classes: HashMap::new(),
    };
    let mut objects = HashMap::new();
    let mut main = None;
    while let Some(t) = parser.input.data_type() {
        match t {
            DataType::Declare => parser.read_declaration()?,
            DataType::Object => {
                let class = parser.input.name()?;
                let id = parser.input.identifier()?;
                let creatable = parser
                    .classes
                    .get(&class)
                    .ok_or_else(|| {
                        ObjectStreamError::new(format!("Object of undeclared class {class}"))
                    })?
                    .local
                    .is_some_and(|l| !l.is_abstract);
                if id != 0 && creatable {
                    let fields = parser.read_class_data(&class, true)?;
                    objects
                        .entry(id)
                        .or_insert_with(|| Rc::new(Object { class, fields }));
                    main.get_or_insert(id);
                } else {
                    parser.read_class_data(&class, false)?;
                }
            }
            _ => return Err(ObjectStreamError::new("Invalid or out of place token")),
        }
    }
    let main = main.ok_or_else(|| ObjectStreamError::new("Stream contains no object"))?;
    let mut r = ReadContext {
        objects,
        cache: HashMap::new(),
        in_progress: Vec::new(),
        shapes: HashMap::new(),
    };
    let object = r.objects[&main].clone();
    r.in_progress.push(main);
    T::from_object(&object, &mut r)?.ok_or_else(|| {
        ObjectStreamError::new(format!("Main object of unexpected class {}", object.class))
    })
}

/// Whether an attribute the stream declares has the type `decl`.
fn is_type(decl: TypeDecl, depth: u32, t: DataType, class: &str) -> bool {
    decl.depth == depth
        && match decl.kind {
            Kind::Primitive(p) => t == p,
            Kind::Instance(c) | Kind::Ref(c) => t == DataType::Instance && class == c,
            Kind::Pointer(c) => t == DataType::Pointer && class == c,
        }
}

impl Parser<'_> {
    fn read_declaration(&mut self) -> Result<()> {
        let name = self.input.name()?;
        let local = class_decl(&name);
        let count = self.input.count()?;
        let mut attributes = Vec::new();
        for _ in 0..count {
            let attr_name = self.input.name()?;
            let invalid = || ObjectStreamError::new("Invalid attribute type");
            let mut data_type = self.input.data_type().ok_or_else(invalid)?;
            let mut depth = 0;
            while data_type == DataType::Array {
                depth += 1;
                data_type = self.input.data_type().ok_or_else(invalid)?;
            }
            let class = if matches!(data_type, DataType::Instance | DataType::Pointer) {
                self.input.name()?
            } else {
                String::new()
            };
            let target = local
                .and_then(|l| l.attributes.iter().find(|(n, _)| *n == attr_name))
                .map(|&(_, decl)| decl)
                .filter(|&decl| {
                    // A vec3 and a dvec3 convert into each other.
                    is_type(decl, depth, data_type, &class)
                        || (depth == 0
                            && decl.depth == 0
                            && matches!(
                                (data_type, decl.kind),
                                (DataType::Vec3, Kind::Primitive(DataType::DVec3))
                                    | (DataType::DVec3, Kind::Primitive(DataType::Vec3))
                            ))
                });
            attributes.push(StreamAttribute {
                name: attr_name,
                depth,
                data_type,
                class,
                target,
            });
        }
        self.classes
            .entry(name)
            .or_insert(StreamClass { local, attributes });
        Ok(())
    }

    /// Reads the attributes of an object or embedded object of a declared class; skips them
    /// unless `create`.
    fn read_class_data(&mut self, class: &str, create: bool) -> Result<Fields> {
        // The declaration is out of the map while its data is read, so a class that contains
        // itself fails instead of recursing forever.
        let decl = self.classes.remove(class).ok_or_else(|| {
            ObjectStreamError::new(format!("Instance of undeclared class {class}"))
        })?;
        let mut fields = Fields::default();
        let mut result = Ok(());
        for a in &decl.attributes {
            result = match a.target.filter(|_| create) {
                Some(target) => self
                    .read_value(a.depth, a.data_type, &a.class, target)
                    .map(|v| fields.push(&a.name, v)),
                None => self.skip(a.depth, a.data_type, &a.class),
            };
            if result.is_err() {
                break;
            }
        }
        self.classes.insert(class.into(), decl);
        result.map(|_| fields)
    }

    fn count(&mut self) -> Result<u32> {
        let n = self.input.count()?;
        // Every element takes at least a byte, which keeps corrupt counts from looping long.
        if n as usize > self.input.remaining() {
            return Err(ObjectStreamError::new("Array is longer than the stream"));
        }
        Ok(n)
    }

    fn read_value(
        &mut self,
        depth: u32,
        data_type: DataType,
        class: &str,
        target: TypeDecl,
    ) -> Result<Value> {
        if depth > 0 {
            let n = self.count()?;
            let element = TypeDecl {
                depth: target.depth - 1,
                kind: target.kind,
            };
            return (0..n)
                .map(|_| self.read_value(depth - 1, data_type, class, element))
                .collect::<Result<_>>()
                .map(Value::Array);
        }
        Ok(match target.kind {
            Kind::Primitive(t) => {
                let v = self.input.primitive(data_type)?;
                match (v, t) {
                    (Value::Vec3(v), DataType::DVec3) => Value::DVec3(v.map(f64::from)),
                    (Value::DVec3(v), DataType::Vec3) => Value::Vec3(v.map(|c| c as f32)),
                    (v, _) => v,
                }
            }
            Kind::Instance(_) => Value::Instance(self.read_class_data(class, true)?),
            Kind::Ref(_) | Kind::Pointer(_) => Value::Ref(self.input.identifier()?),
        })
    }

    fn skip(&mut self, depth: u32, data_type: DataType, class: &str) -> Result<()> {
        if depth > 0 {
            for _ in 0..self.count()? {
                self.skip(depth - 1, data_type, class)?;
            }
            return Ok(());
        }
        match data_type {
            DataType::Instance => self.read_class_data(class, false).map(drop),
            DataType::Pointer => self.input.identifier().map(drop),
            DataType::Declare | DataType::Object | DataType::Array => {
                Err(ObjectStreamError::new("Invalid attribute type"))
            }
            t => self.input.primitive(t).map(drop),
        }
    }
}

/// The objects of a stream being turned into values: references are resolved on demand, each
/// object once per type it is read as, so shared objects stay shared.
pub struct ReadContext {
    objects: HashMap<u32, Rc<Object>>,
    cache: HashMap<(u32, TypeId), Box<dyn Any>>,
    in_progress: Vec<u32>,
    /// Shapes created from the settings read so far, by settings.
    pub(crate) shapes: HashMap<usize, crate::shape::ShapeRef>,
}

impl ReadContext {
    /// The object `id` refers to as a `T`; `None` for the null identifier, a missing object or
    /// one of a class `T` cannot hold.
    pub(crate) fn resolve<T: super::OsRef>(&mut self, id: u32) -> Result<Option<T>> {
        self.resolve_with(id, T::from_object)
    }

    /// Like [`resolve`](Self::resolve), with a custom conversion.
    pub(crate) fn resolve_with<T: Clone + 'static>(
        &mut self,
        id: u32,
        convert: impl FnOnce(&Object, &mut Self) -> Result<Option<T>>,
    ) -> Result<Option<T>> {
        if id == 0 {
            return Ok(None);
        }
        let key = (id, TypeId::of::<T>());
        if let Some(v) = self.cache.get(&key) {
            return Ok(v.downcast_ref::<T>().cloned());
        }
        if self.in_progress.contains(&id) {
            return Err(ObjectStreamError::new(
                "Objects refer to each other in a cycle",
            ));
        }
        let Some(object) = self.objects.get(&id).cloned() else {
            return Ok(None);
        };
        self.in_progress.push(id);
        let result = convert(&object, self);
        self.in_progress.pop();
        if let Ok(Some(v)) = &result {
            self.cache.insert(key, Box::new(v.clone()));
        }
        result
    }
}
