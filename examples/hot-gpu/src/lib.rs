//! An example hot module that puts GPU work into the frame as data. `gpu_counter.create` gives
//! the module's singleton entity a 16-word `luna-renderer::GpuBuffer`, a compute
//! `luna-renderer::RenderPass` in the `simulate` slot whose shader adds `i + 1` to word `i` every
//! frame, and a `luna-renderer::GpuReadback` of the buffer. `gpu_counter.read` returns the words
//! of the newest readback. Its manifest, `gpu_counter.luna`, asks for the grant `gpu`.

use luna_abi::{Capability, Chunk, Host, HotModule, bytes_of, status};

const WORDS: u32 = 16;

/// Adds `i + 1` to word `i` of the buffer each time it runs.
const SHADER: &str = "
@group(0) @binding(0) var<storage, read_write> data: array<u32>;
@compute @workgroup_size(16)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if id.x < arrayLength(&data) { data[id.x] += id.x + 1u; }
}";

/// `luna-renderer::GpuBuffer`.
#[repr(C)]
#[derive(Clone, Copy)]
struct GpuBuffer {
    size: u32,
    usage: u32,
}

/// `luna-renderer::RenderPass`; entities are their bits, 0 for none.
#[repr(C)]
#[derive(Clone, Copy)]
struct RenderPass {
    shader: u64,
    args: u64,
    target: u64,
    slot: u32,
    kind: u32,
    order: i32,
    groups: [u32; 3],
    args_offset: u32,
    _pad: u32,
}

/// `luna-renderer::GpuReadback`.
#[repr(C)]
#[derive(Clone, Copy)]
struct GpuReadback {
    source: u64,
    offset: u32,
    size: u32,
}

const CREATE: u32 = 0;
const READ: u32 = 1;
const SINGLETON: &str = "gpu_counter";

fn create(host: Host) -> Result<(), i32> {
    let e = host.singleton(SINGLETON)?;
    let id = |name: &str| host.component_id(&format!("luna-renderer::{name}"));
    let buffer = GpuBuffer {
        size: 4 * WORDS,
        usage: 1, // STORAGE
    };
    let pass = RenderPass {
        shader: e,
        args: 0,
        target: 0,
        slot: host.intern("simulate")?,
        kind: 0, // COMPUTE
        order: 0,
        groups: [1, 1, 1],
        args_offset: 0,
        _pad: 0,
    };
    let readback = GpuReadback {
        source: e,
        offset: 0,
        size: 4 * WORDS,
    };
    // SAFETY: the structs have no padding bytes.
    unsafe {
        host.insert(e, id("GpuBuffer")?, bytes_of(&buffer))?;
        host.insert(e, id("RenderPass")?, bytes_of(&pass))?;
        host.insert(e, id("GpuReadback")?, bytes_of(&readback))?;
    }
    host.set_blob(e, host.blob_id("luna-renderer::wgsl")?, SHADER.as_bytes())?;
    // The pass binds its own entity's buffer at binding 0.
    host.set_blob(
        e,
        host.blob_id("luna-renderer::bindings")?,
        &e.to_le_bytes(),
    )?;
    host.set_result("{}")
}

fn read(host: Host) -> Result<(), i32> {
    let e = host.singleton(SINGLETON)?;
    let words = match host.blob(e, host.blob_id("luna-renderer::readback")?) {
        Ok(bytes) => bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|w| u32::from_le_bytes(*w).to_string())
            .collect::<Vec<_>>()
            .join(","),
        Err(status::NOT_FOUND) => return host.set_result(r#"{"words":null}"#),
        Err(s) => return Err(s),
    };
    host.set_result(&format!(r#"{{"words":[{words}]}}"#))
}

struct GpuCounter;

impl HotModule for GpuCounter {
    fn load(host: Host) -> Result<(), i32> {
        let create = Capability {
            id: "gpu_counter.create",
            title: "Create the GPU counter",
            summary: "Adds the counting buffer, its compute pass in the simulate slot and its readback.",
            description: "Spawns on the module's singleton a 16-word `luna-renderer::GpuBuffer`, a compute `luna-renderer::RenderPass` whose WGSL adds i + 1 to word i every frame, and a `luna-renderer::GpuReadback` of the buffer. Needs the grant `gpu`.",
            keywords: &["gpu", "compute", "simulate", "readback"],
            effects: "mutating",
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{}}"#,
            output_schema: None,
            examples: &[("{}", "start counting on the GPU")],
        };
        host.register_capability(&create.to_json(), CREATE)?;
        let read = Capability {
            id: "gpu_counter.read",
            title: "Read the GPU counter",
            summary: "The words of the newest readback of the counting buffer.",
            description: "Null until the first readback arrived, a few frames after `gpu_counter.create`. Returns `{words: [u32; 16] | null}`.",
            keywords: &["gpu", "readback"],
            effects: "read_only",
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{}}"#,
            output_schema: None,
            examples: &[("{}", "read the counts back")],
        };
        host.register_capability(&read.to_json(), READ)
    }

    fn run_chunk(_: u32, _: Chunk<'_>) -> Result<(), i32> {
        Err(status::NOT_FOUND)
    }

    fn invoke(capability: u32, host: Host, _: &str) -> Result<(), i32> {
        match capability {
            CREATE => create(host),
            READ => read(host),
            _ => Err(status::NOT_FOUND),
        }
    }
}

luna_abi::luna_module!(GpuCounter, manifest = "gpu_counter.luna");
