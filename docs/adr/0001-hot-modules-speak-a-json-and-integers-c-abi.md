# Hot modules speak a C ABI of integers, byte ranges and JSON, and keep no state of their own

Hot modules are loaded as native `cdylib`s and as `.wasm` files run by wasmi on both native and the browser. One ABI has to serve function-pointer tables and wasm imports, where pointers are offsets into a separate memory. So every host function takes only integers and `(ptr, len)` ranges, and descriptors (components, systems, capabilities) travel as JSON text, parsed once at registration. Hot modules also keep no state outside the Registry. There is no `save_state` hook: reload means unload the code and load it again against the same Registry data.

## Considered options

- **`#[repr(C)]` descriptor structs**: rejected. The wasm host would have to decode wasm32 struct layouts from guest memory.
- **abi_stable / stabby / Rust `dylib`**: rejected. They cannot unload, or they pass Rust-shaped types that C and scripts cannot use.
- **Browser-native `WebAssembly.instantiate` for web hot modules**: deferred. It is faster, but it can only be tested in a browser. wasmi gives one tested path on every target. Browser-native instantiation can be added later behind the same ABI.

## Consequences

- Hot-module chunk access on wasm costs a copy in and out per chunk. Native access is zero-copy.
- Unload is cheap and safe because the Registry holds every piece of state.

## Status

The ABI shape stands; ABI 2 (ADR 0015, ADR 0020) adds a machine-readable description and one status table. "Keep no state of their own" is superseded by ADR 0011: every module, hot or static, may keep a cache the Registry can rebuild and a state blob on its singleton.

ADR 0024 supersedes the wasm parts: hot modules are native shared libraries only, and scripts are the flexible, cross-platform extension (ADR 0023).
