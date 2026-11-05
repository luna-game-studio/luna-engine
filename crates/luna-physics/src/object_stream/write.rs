//! Writing a stream: the main object gets identifier 1; every object it references gets the
//! next identifier when it is first referenced and is written after the objects before it.
//! Each object is preceded by the declarations of its class and the classes that class uses
//! that were not declared yet.

use std::any::Any;
use std::collections::{HashMap, HashSet, VecDeque};

use super::binary::BinaryOut;
use super::text::TextOut;
use super::{
    DataType, Fields, Kind, Object, ObjectStreamError, OsObject, OsRef, Result, StreamType,
    TypeDecl, Value, class_decl,
};

/// A sink of stream tokens; the hints lay out the text format.
pub(super) trait Output {
    fn data_type(&mut self, t: DataType);
    fn name(&mut self, name: &str);
    fn identifier(&mut self, id: u32);
    fn count(&mut self, n: u32);
    fn primitive(&mut self, v: &Value);
    fn next_item(&mut self) {}
    fn indent_up(&mut self) {}
    fn indent_down(&mut self) {}
    fn finish(self: Box<Self>) -> Vec<u8>;
}

type Pending = Box<dyn FnOnce(&mut WriteContext) -> Object>;

/// Collects the objects of a stream while values are turned into attributes.
pub struct WriteContext {
    ids: HashMap<usize, u32>,
    next_id: u32,
    pending: VecDeque<(u32, Pending)>,
    /// Keeps referenced objects alive, so their addresses stay unique while writing.
    keep: Vec<Box<dyn Any>>,
    error: Option<ObjectStreamError>,
}

impl WriteContext {
    /// A reference to `object`, which is written later (once, however often it is referenced).
    pub(crate) fn reference<T: OsRef>(&mut self, object: &T) -> Value {
        self.reference_with(object.key(), object.clone(), |o, w| o.to_object(w))
    }

    /// A reference to `object` with key `key`, written by `write`.
    pub(crate) fn reference_with<T: Clone + 'static>(
        &mut self,
        key: Option<usize>,
        object: T,
        write: fn(&T, &mut WriteContext) -> Object,
    ) -> Value {
        if let Some(&id) = key.and_then(|k| self.ids.get(&k)) {
            return Value::Ref(id);
        }
        let id = self.next_id;
        self.next_id += 1;
        if let Some(k) = key {
            self.ids.insert(k, id);
        }
        self.keep.push(Box::new(object.clone()));
        self.pending
            .push_back((id, Box::new(move |w| write(&object, w))));
        Value::Ref(id)
    }

    /// Records why the stream cannot be written (the first reason wins).
    pub(crate) fn fail(&mut self, message: impl Into<String>) {
        self.error
            .get_or_insert_with(|| ObjectStreamError::new(message));
    }
}

pub(super) fn write_object<T: OsObject>(object: &T, stream_type: StreamType) -> Result<Vec<u8>> {
    let mut w = WriteContext {
        ids: HashMap::new(),
        next_id: 2,
        pending: VecDeque::new(),
        keep: Vec::new(),
        error: None,
    };
    let mut objects = vec![(1, object.to_object(&mut w))];
    while let Some((id, write)) = w.pending.pop_front() {
        let o = write(&mut w);
        objects.push((id, o));
    }
    if let Some(e) = w.error {
        return Err(e);
    }
    let out: Box<dyn Output> = match stream_type {
        StreamType::Text => Box::new(TextOut::new()),
        StreamType::Binary => Box::new(BinaryOut::new()),
    };
    let mut s = Serializer {
        out,
        declared: HashSet::new(),
    };
    for (id, o) in &objects {
        s.object(*id, o)?;
    }
    Ok(s.out.finish())
}

struct Serializer {
    out: Box<dyn Output>,
    declared: HashSet<&'static str>,
}

fn undeclared(class: &str) -> ObjectStreamError {
    ObjectStreamError::new(format!("Class {class} has no attribute table"))
}

impl Serializer {
    fn object(&mut self, id: u32, o: &Object) -> Result<()> {
        let decl = class_decl(&o.class).ok_or_else(|| undeclared(&o.class))?;
        self.declare(decl.name)?;
        self.out.next_item();
        self.out.next_item();
        self.out.data_type(DataType::Object);
        self.out.name(&o.class);
        self.out.identifier(id);
        self.class_data(decl.name, &o.fields)
    }

    /// Declares `class` and, breadth first, the classes its attributes use.
    fn declare(&mut self, class: &'static str) -> Result<()> {
        if !self.declared.insert(class) {
            return Ok(());
        }
        let mut queue = vec![class];
        let mut next = 0;
        while let Some(&name) = queue.get(next) {
            next += 1;
            let decl = class_decl(name).ok_or_else(|| undeclared(name))?;
            self.out.next_item();
            self.out.next_item();
            self.out.data_type(DataType::Declare);
            self.out.name(name);
            self.out.count(decl.attributes.len() as u32);
            self.out.indent_up();
            for &(attr, t) in &decl.attributes {
                if let Some(c) = t.class()
                    && self.declared.insert(c)
                {
                    queue.push(c);
                }
                self.out.next_item();
                self.out.name(attr);
                for _ in 0..t.depth {
                    self.out.data_type(DataType::Array);
                }
                match t.kind {
                    Kind::Primitive(p) => self.out.data_type(p),
                    Kind::Instance(c) | Kind::Ref(c) => {
                        self.out.data_type(DataType::Instance);
                        self.out.name(c);
                    }
                    Kind::Pointer(c) => {
                        self.out.data_type(DataType::Pointer);
                        self.out.name(c);
                    }
                }
            }
            self.out.indent_down();
        }
        Ok(())
    }

    fn class_data(&mut self, class: &str, fields: &Fields) -> Result<()> {
        let decl = class_decl(class).ok_or_else(|| undeclared(class))?;
        self.out.indent_up();
        for (&(attr, t), (name, v)) in decl.attributes.iter().zip(&fields.0) {
            debug_assert_eq!(attr, name, "attributes of {class} out of order");
            self.value(t, v)?;
        }
        self.out.indent_down();
        Ok(())
    }

    fn value(&mut self, t: TypeDecl, v: &Value) -> Result<()> {
        match (t.depth, t.kind, v) {
            (1.., _, Value::Array(elements)) => {
                let element = TypeDecl {
                    depth: t.depth - 1,
                    kind: t.kind,
                };
                self.out.next_item();
                self.out.count(elements.len() as u32);
                self.out.indent_up();
                for e in elements {
                    self.value(element, e)?;
                }
                self.out.indent_down();
            }
            (0, Kind::Instance(c), Value::Instance(fields)) => self.class_data(c, fields)?,
            (0, Kind::Ref(_) | Kind::Pointer(_), Value::Ref(id)) => {
                self.out.next_item();
                self.out.identifier(*id);
            }
            (0, Kind::Primitive(_), v) => {
                self.out.next_item();
                self.out.primitive(v);
            }
            _ => {
                return Err(ObjectStreamError::new(format!(
                    "Value {v:?} does not match its declaration {t:?}"
                )));
            }
        }
        Ok(())
    }
}
