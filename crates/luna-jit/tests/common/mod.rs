//! Runs a script module's typed functions in two forms over the same rows: the Rust the
//! emitter writes, built as a library, and the code the typed tier generates; a host that
//! records what either does.

#![allow(dead_code)]

use std::collections::HashMap;

use luna_abi::status;
use luna_app::{HostScope, NativeLibrary, host_table, with_handle};
use luna_ecs::{Entity, RawChunk};
use serde_json::Value;

/// The first id of the functions of both forms.
pub const IDS: u32 = 0x8000_0000;

/// The entity the host refuses to insert a component on.
pub const REFUSED: u64 = 77;

/// What the host of a call saw.
#[derive(Default, Debug, PartialEq, Clone)]
pub struct World {
    /// The capture record of the callback the call runs.
    pub captures: Vec<u8>,
    /// Components by entity and component id; any other entity has none.
    pub components: HashMap<(u64, u32), Vec<u8>>,
    /// The status, site and message compiled code reported before it returned.
    pub failed: Option<(i32, u32, String)>,
    /// Each host call that changes something, in order.
    pub log: Vec<String>,
    read: Vec<u8>,
}

impl HostScope for World {
    fn closure(&mut self) -> Result<&[u8], i32> {
        Ok(&self.captures)
    }

    fn read_component(&mut self, entity: u64, component: u32) -> Result<&[u8], i32> {
        let found = self.components.get(&(entity, component));
        self.read = found.ok_or(status::NOT_FOUND)?.clone();
        Ok(&self.read)
    }

    fn get(&mut self, entity: u64, component: u32) -> Result<&[u8], i32> {
        self.read_component(entity, component)
    }

    fn events_send(&mut self, channel: u32, record: &[u8], _: &[u8]) -> i32 {
        self.log.push(format!("send {channel} {record:?}"));
        status::OK
    }

    fn insert(&mut self, entity: u64, component: u32, bytes: &[u8]) -> i32 {
        self.log
            .push(format!("insert {entity} {component} {bytes:?}"));
        // The host refuses one entity.
        if entity == REFUSED {
            status::DENIED
        } else {
            status::OK
        }
    }

    fn remove(&mut self, entity: u64, component: u32) -> i32 {
        self.log.push(format!("remove {entity} {component}"));
        status::OK
    }

    fn despawn(&mut self, entity: u64) -> i32 {
        self.log.push(format!("despawn {entity}"));
        status::OK
    }

    fn attach(&mut self, child: u64, parent: u64, before: u64) -> i32 {
        self.log.push(format!("attach {child} {parent} {before}"));
        status::OK
    }

    fn detach(&mut self, entity: u64) -> i32 {
        self.log.push(format!("detach {entity}"));
        status::OK
    }

    fn api_call(&mut self, api: u32, entry: u32, input: &[u8], output: &mut [u8]) -> i32 {
        self.log.push(format!("api {api} {entry} {input:?}"));
        output.fill(3);
        status::OK
    }

    fn component_size(&mut self, id: u32) -> Result<usize, i32> {
        Ok(id as usize)
    }

    fn spawn_entity(&mut self, ids: &[u32], data: &[u8]) -> Result<u64, i32> {
        self.log.push(format!("spawn {ids:?} {data:?}"));
        Ok(1000 + self.log.len() as u64)
    }

    fn mark_changed(&mut self, row: u32) -> i32 {
        self.log.push(format!("mark {row}"));
        status::OK
    }

    fn chunk_time(&mut self) -> Result<(f64, u64), i32> {
        Ok((0.25, 7))
    }

    fn call_script(&mut self, function: u32, args: &[u8], _: &mut [u8]) -> i32 {
        self.log.push(format!("script {function} {args:?}"));
        0
    }

    fn fail(&mut self, status: i32, site: u32, msg: &[u8]) -> i32 {
        self.failed = Some((status, site, String::from_utf8_lossy(msg).into_owned()));
        status::OK
    }
}

/// A module in both forms.
pub struct Forms {
    pub typed: luna_tsc::Typed,
    pub jit: luna_jit::Library,
    rust: NativeLibrary,
    description: Value,
}

/// Which form runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Form {
    Rust,
    Jit,
}

pub const FORMS: [Form; 2] = [Form::Rust, Form::Jit];

/// Module `name`, whose only file is `source`, typed against its own declarations, built as
/// the emitted Rust's library and lowered by the typed tier.
pub fn forms(name: &str, source: &str) -> Forms {
    forms_providing(name, source, Vec::new())
}

/// [`forms`] of a module that provides the API tables `provides` describe.
pub fn forms_providing(name: &str, source: &str, provides: Vec<Value>) -> Forms {
    let module = luna_tsc::Module {
        name: name.into(),
        files: vec![("main.ts".into(), source.into())],
        contracts: Vec::new(),
        provides,
    };
    let typed = luna_tsc::typed(&module, IDS).unwrap();
    let jit = luna_jit::compile(&typed, IDS).unwrap();
    let manifest = format!("[module {name}]\nversion = \"0.1.0\"\n");
    let built = luna_tsc::testing::build(&module, &manifest).unwrap();
    let rust = NativeLibrary::open(&built.library).unwrap();
    struct Refuse;
    impl HostScope for Refuse {}
    assert_eq!(with_handle(&mut Refuse, |h| rust.load(h)), 0);
    let description = serde_json::from_str(&typed.description).unwrap();
    Forms {
        typed,
        jit,
        rust,
        description,
    }
}

impl Forms {
    /// The description of function `key`: its id, kind, captures and signature.
    pub fn function(&self, key: &str) -> &Value {
        let all = self.description["functions"].as_array().unwrap();
        let found = all.iter().find(|f| f["key"] == key);
        found.unwrap_or_else(|| panic!("`{key}` did not compile: {:#?}", self.typed.warnings))
    }

    /// The capture record of function `key` from each capture's value: a number, an entity's
    /// number or a handle's id.
    pub fn captures(&self, key: &str, value: impl Fn(&str) -> f64) -> Vec<u8> {
        let mut out = Vec::new();
        for c in self.function(key)["captures"].as_array().unwrap() {
            let v = value(c[0].as_str().unwrap());
            match c[1].as_str().unwrap() {
                "handle" => out.extend((v as u32).to_le_bytes()),
                "bool" => out.push(u8::from(v != 0.0)),
                _ => out.extend(v.to_le_bytes()),
            }
        }
        out
    }

    /// Runs system `key` over `rows` rows of `columns` (one per query term) in `form`, with
    /// `world` as its host: the status it returns.
    pub fn run(
        &self,
        form: Form,
        key: &str,
        world: &mut World,
        rows: usize,
        columns: &mut [Vec<u8>],
    ) -> i32 {
        let id = self.function(key)["id"].as_u64().unwrap() as u32;
        // Generation 1, so an entity's number is past 2^32.
        let entity = |k: u64| Entity::from_bits(1 << 32 | k).expect("an entity");
        let entities: Vec<Entity> = (1..=rows as u64).map(entity).collect();
        let columns: Vec<*mut u8> = columns.iter_mut().map(|c| c.as_mut_ptr()).collect();
        let chunk = RawChunk {
            entities: &entities,
            columns: &columns,
            len: rows,
            marks: std::ptr::null_mut(),
        };
        with_handle(world, |h| match form {
            Form::Rust => self.rust.run_chunk(id, h, &chunk),
            // SAFETY: the columns hold `rows` rows of the terms' layouts and the entities
            // `rows` ids, as the Rust form takes them.
            Form::Jit => unsafe {
                self.jit.run_chunk(
                    host_table(),
                    id,
                    h,
                    rows,
                    entities.as_ptr().cast(),
                    columns.as_ptr(),
                )
            },
        })
    }

    /// Calls function `key` with `args` encoded by its parameters in `form`: its status or
    /// its encoded result.
    pub fn call(
        &self,
        form: Form,
        key: &str,
        world: &mut World,
        args: &[u8],
    ) -> Result<Vec<u8>, i32> {
        let id = self.function(key)["id"].as_u64().unwrap() as u32;
        let mut out = vec![0u8; 256];
        let n = with_handle(world, |h| match form {
            Form::Rust => self.rust.call(id, h, args, &mut out),
            // SAFETY: `h` is the handle of `world`'s call.
            Form::Jit => unsafe { self.jit.call(host_table(), id, h, args, &mut out) },
        });
        if n < 0 {
            return Err(n);
        }
        out.truncate(n as usize);
        Ok(out)
    }
}
