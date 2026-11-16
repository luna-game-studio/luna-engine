//! A host that records what compiled code does with it, for the forms' runs to be compared.

use std::collections::HashMap;

use luna_abi::status;
use luna_app::HostScope;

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
    pub read: Vec<u8>,
    /// The module's cell block; none when empty.
    pub cells: Vec<f64>,
    /// The events of every channel the call reads: `seq`, `step`, whether resimulating, and
    /// the record.
    pub events: Vec<(u64, u64, bool, Vec<u8>)>,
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

    fn cells(&mut self) -> Result<*mut u8, i32> {
        match self.cells.is_empty() {
            true => Err(status::NOT_FOUND),
            false => Ok(self.cells.as_mut_ptr().cast()),
        }
    }

    fn read_events(&mut self, _: u32, since: u64) -> Result<(Vec<u8>, u64), i32> {
        let from: Vec<_> = self.events.iter().filter(|e| e.0 >= since).collect();
        let next = from.last().map_or(since, |e| e.0 + 1);
        let packed = (from.iter()).map(|e| (e.0, e.1, e.2, &e.3[..], &[][..]));
        Ok((luna_abi::pack_read_events(packed), next))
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
