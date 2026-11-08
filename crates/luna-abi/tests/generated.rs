//! `src/host.rs` (the `LunaHostV2` table and the wasm import list) is generated from the host
//! functions of `abi.json`. Set `LUNA_UPDATE_ABI=1` to rewrite it instead of failing.

use std::fmt::Write;
use std::path::Path;

use serde_json::Value;

fn rust_type(c: &str) -> &'static str {
    match c {
        "void" => "()",
        "int32_t" => "i32",
        "uint32_t" => "u32",
        "uint64_t" => "u64",
        "const uint8_t*" => "*const u8",
        "uint8_t*" => "*mut u8",
        "const uint32_t*" => "*const u32",
        "uint32_t*" => "*mut u32",
        "uint64_t*" => "*mut u64",
        other => panic!("abi.json: host functions cannot take or return `{other}`"),
    }
}

fn signature(f: &Value) -> String {
    let params: Vec<String> = f["params"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            let ty = rust_type(p["type"].as_str().unwrap());
            format!("{}: {ty}", p["name"].as_str().unwrap())
        })
        .collect();
    let ret = match rust_type(f["result"].as_str().unwrap()) {
        "()" => String::new(),
        r => format!(" -> {r}"),
    };
    format!("({}){ret}", params.join(", "))
}

fn generate(abi: &Value) -> String {
    let major = abi["abi"]["major"].as_u64().unwrap();
    let host: Vec<&Value> = abi["functions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| {
            f["surfaces"]
                .as_array()
                .unwrap()
                .iter()
                .any(|s| s == "host")
        })
        .collect();
    let mut out = String::new();
    out.push_str(
        "// Generated from abi.json by tests/generated.rs; do not edit. After changing abi.json run\n\
         // `LUNA_UPDATE_ABI=1 cargo test -p luna-abi --test generated`.\n\n",
    );
    writeln!(
        out,
        "/// The host ABI's minor version: the `since` of the newest host or C function.\n\
         pub const ABI_MINOR: u32 = {};\n",
        abi["abi"]["minor"].as_u64().unwrap()
    )
    .unwrap();
    writeln!(
        out,
        "/// The host functions, passed to `luna_module_load` on native targets. On wasm the same\n\
         /// functions are imports from [`crate::HOST_IMPORT_MODULE`], named like the fields.\n\
         #[repr(C)]\n\
         pub struct LunaHostV{major} {{\n    \
         /// `size_of::<LunaHostV{major}>()` of the host; functions appended later lie beyond it.\n    \
         pub size: u32,"
    )
    .unwrap();
    for f in &host {
        let name = f["name"].as_str().unwrap();
        let thread = f["thread"].as_str().unwrap();
        let doc = f["doc"].as_str().unwrap_or("");
        writeln!(out, "    /// Thread class `{thread}`. {doc}").unwrap();
        writeln!(
            out,
            "    pub {name}: unsafe extern \"C\" fn{},",
            signature(f)
        )
        .unwrap();
    }
    out.push_str("}\n\n");
    writeln!(
        out,
        "#[cfg(target_arch = \"wasm32\")]\n\
         pub(crate) mod imports {{\n    \
         #[link(wasm_import_module = \"luna_host_v{major}\")]\n    \
         unsafe extern \"C\" {{"
    )
    .unwrap();
    for f in &host {
        writeln!(
            out,
            "        pub fn {}{};",
            f["name"].as_str().unwrap(),
            signature(f)
        )
        .unwrap();
    }
    out.push_str("    }\n}\n");
    out
}

#[test]
fn the_host_table_and_wasm_imports_match_the_abi_description() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let abi: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("abi.json")).unwrap()).unwrap();
    let generated = generate(&abi);
    let path = dir.join("src/host.rs");
    let current = std::fs::read_to_string(&path).unwrap_or_default();
    if current != generated {
        if std::env::var_os("LUNA_UPDATE_ABI").is_some() {
            std::fs::write(&path, generated).unwrap();
        } else {
            panic!("src/host.rs is stale; rerun with LUNA_UPDATE_ABI=1 to regenerate it");
        }
    }
}
