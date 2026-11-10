//! The design's example files parse, and are already in the canonical writer's form.

use std::path::{Path, PathBuf};

fn examples() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "luna") {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    walk(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/design/assets-examples"),
        &mut out,
    );
    out.sort();
    out
}

#[test]
fn every_example_file_parses_and_is_written_back_unchanged() {
    let files = examples();
    assert!(files.len() >= 17, "found {} example files", files.len());
    for path in files {
        let text = std::fs::read_to_string(&path).unwrap();
        let doc = asset_text::parse(&text).unwrap_or_else(|e| panic!("{}:{e}", path.display()));
        let written = asset_text::write(&doc);
        if written != text {
            let line = written
                .lines()
                .zip(text.lines())
                .position(|(a, b)| a != b)
                .map_or(written.lines().count().min(text.lines().count()), |i| i);
            panic!(
                "{} is not canonical at line {}:\n  file:    {:?}\n  written: {:?}",
                path.display(),
                line + 1,
                text.lines().nth(line),
                written.lines().nth(line)
            );
        }
    }
}

#[test]
fn the_first_section_of_each_example_names_its_kind() {
    for path in examples() {
        let doc = asset_text::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let kind = doc.sections[0].kind.as_str();
        assert!(
            [
                "scene", "material", "import", "preset", "module", "docs", "project", "package"
            ]
            .contains(&kind),
            "{}: {kind}",
            path.display()
        );
    }
}

#[test]
fn a_messy_file_is_written_in_canonical_layout() {
    let messy = "// file\n[scene   id=4nqfxpn5nv]\n\n\nTransform.translation=(0,1,  2)   // up\n\
                 Looks.materials = [&a,\n   &b,]\n[entity a]\nMaterial.roughness =0.5\n";
    let doc = asset_text::parse(messy).unwrap();
    assert_eq!(
        asset_text::write(&doc),
        "// file\n[scene id=4nqfxpn5nv]\nTransform.translation = (0, 1, 2) // up\n\
         Looks.materials = [&a, &b]\n\n[entity a]\nMaterial.roughness = 0.5\n"
    );
}

#[test]
fn errors_name_the_line_and_column() {
    let cases = [
        ("[scene]\nTransform.translation = (0, 1\n", "3:1"),
        ("[scene]\nRigidBody.mass = 5 kg\n", "2:20"),
        ("Transform\n", "1:1"),
        ("[scene]\nMaterial.base_color = #12345\n", "2:23"),
        ("[scene]\nLooks.cube = @cube.lvgm#ABC\n", "2:14"),
        (
            "[scene]\nx = [1, // no comments inside values\n 2]\n",
            "2:9",
        ),
    ];
    for (text, at) in cases {
        let e = asset_text::parse(text).expect_err(text);
        assert!(e.to_string().starts_with(at), "{text:?}: {e}");
    }
}

#[test]
fn text_blocks_drop_the_closing_line_indentation() {
    let doc =
        asset_text::parse("[docs]\n\n[example]\ncode = \"\"\"\n    a\n\n      b\n    \"\"\"\n")
            .unwrap();
    let asset_text::Value::Text(t) = doc.sections[1].lines[0].value.as_ref().unwrap() else {
        panic!("not a text block");
    };
    assert_eq!(t, "a\n\n  b\n");
}
