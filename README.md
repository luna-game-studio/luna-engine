# luna-engine

A Rust game engine for native (Vulkan) and the browser (WebGPU): archetype ECS with row-range parallel queries, hot-pluggable modules and plugins, an RHI with Vulkan and WebGPU backends, a render graph driving a GPU-driven visibility-buffer deferred renderer with virtual geometry, MCP access for agents with progressive disclosure and doc query, and a C API.

Run the FPS and Replay example with `cargo run -p fps-and-replay --features vulkan`. [Play and build instructions](docs/demo.md)

[Engine documentation](docs/README.md)

```sh
tools/remote.sh cargo test-all              # all tests on every backend (GPU tests skip without an adapter)
tools/remote.sh cargo clippy-all
cargo run -p luna-mcp                       # MCP bridge for agents (stdio)
```

Builds and tests run on a separate build machine; `tools/remote.sh` copies the code there and
runs the command. See [AGENTS.md](AGENTS.md).
