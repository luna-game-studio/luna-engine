use std::path::Path;

/// Set `LUNA_UPDATE_HEADER=1` to rewrite the checked-in header instead of failing.
#[test]
fn the_checked_in_header_matches_the_generated_one() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let config = cbindgen::Config::from_file(dir.join("cbindgen.toml")).unwrap();
    let mut generated = Vec::new();
    cbindgen::generate_with_config(dir, config)
        .expect("cbindgen generates the header")
        .write(&mut generated);
    let path = dir.join("include/luna.h");
    let current = std::fs::read(&path).unwrap_or_default();
    if current != generated {
        if std::env::var_os("LUNA_UPDATE_HEADER").is_some() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &generated).unwrap();
        } else {
            panic!("include/luna.h is stale; rerun with LUNA_UPDATE_HEADER=1 to regenerate it");
        }
    }
}

/// `(name, [(param name, param type)], result)` with types spelled as in `abi.json`:
/// `struct ` dropped and `*` attached to the type (`const uint8_t*`).
type Decl = (String, Vec<(String, String)>, String);

/// The `luna_*` function declarations of a cbindgen header.
fn declarations(header: &str) -> Vec<Decl> {
    let text: String = header
        .lines()
        .map(|l| l.split("//").next().unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    let mut out = Vec::new();
    let mut line_at = 0;
    for line in text.split('\n') {
        let start = line_at;
        line_at += line.len() + 1;
        let Some(at) = line.find(" luna_") else {
            continue;
        };
        let ret = line[..at].trim();
        if ret.is_empty() || ret.contains(['(', '#', '{']) {
            continue;
        }
        let rest = &line[at + 1..];
        let Some(open) = rest.find('(') else { continue };
        let name = rest[..open].to_string();
        // The parameters may span several lines; take the text up to the closing `)`.
        let from = start + at + 1 + open + 1;
        let close = text[from..].find(')').unwrap();
        let params = text[from..from + close]
            .split(',')
            .map(|p| p.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|p| !p.is_empty() && p != "void")
            .map(|p| {
                let p = p.replace("struct ", "");
                let split = p
                    .rfind(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .unwrap()
                    + 1;
                let ty = p[..split].replace(" *", "*").trim().to_string();
                (p[split..].to_string(), ty)
            })
            .collect();
        out.push((name, params, ret.to_string()));
    }
    out
}

fn described(abi: &serde_json::Value) -> Vec<Decl> {
    let functions = abi["functions"].as_array().unwrap();
    functions
        .iter()
        .filter(|f| {
            f["surfaces"]
                .as_array()
                .unwrap()
                .iter()
                .any(|s| s == "capi")
        })
        .map(|f| {
            let params = f["params"].as_array().unwrap().iter();
            let params = params
                .map(|p| {
                    let s = |k: &str| p[k].as_str().unwrap().to_string();
                    (s("name"), s("type"))
                })
                .collect();
            let s = |k: &str| f[k].as_str().unwrap().to_string();
            (s("name"), params, s("result"))
        })
        .collect()
}

#[test]
fn the_header_declares_exactly_the_c_functions_of_the_abi_description() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let header = std::fs::read_to_string(dir.join("include/luna.h")).unwrap();
    let abi: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("../luna-abi/abi.json")).unwrap())
            .unwrap();
    let mut in_header = declarations(&header);
    let mut in_abi = described(&abi);
    in_header.sort();
    in_abi.sort();
    let missing: Vec<_> = in_abi.iter().filter(|d| !in_header.contains(d)).collect();
    let extra: Vec<_> = in_header.iter().filter(|d| !in_abi.contains(d)).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "luna.h and abi.json disagree.\ndescribed but not declared: {missing:#?}\ndeclared but not described: {extra:#?}"
    );
}

#[test]
fn declarations_are_read_with_their_parameter_types() {
    let header = "// LunaStatus luna_commented(void);\n\
                  LunaStatus luna_spawn(struct LunaApp *app,\n                      const uint32_t *ids,\n                      LunaApp **out);\n\
                  LunaStatus luna_none(void);\n";
    let s = |x: &str| x.to_string();
    assert_eq!(
        declarations(header),
        vec![
            (
                s("luna_spawn"),
                vec![
                    (s("app"), s("LunaApp*")),
                    (s("ids"), s("const uint32_t*")),
                    (s("out"), s("LunaApp**"))
                ],
                s("LunaStatus")
            ),
            (s("luna_none"), vec![], s("LunaStatus")),
        ]
    );
}
