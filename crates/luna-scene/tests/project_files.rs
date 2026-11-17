//! The files below a directory of the project, from its root and its mounted packs.

use std::path::Path;

use luna_app::App;
use luna_scene::{
    AssetsModule, PackEntry, SceneModule, mount, project_file_source, project_files, write_pack,
};

fn pack(entries: &[(&str, &str)]) -> Vec<u8> {
    write_pack(
        entries
            .iter()
            .map(|(path, data)| PackEntry {
                id: 0,
                kind: "raw".into(),
                path: path.to_string(),
                data: data.as_bytes().to_vec(),
            })
            .collect(),
    )
}

#[test]
fn project_files_lists_the_root_natively_and_the_newest_mount_first() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("project-files");
    let _ = std::fs::remove_dir_all(&root);
    for (path, text) in [
        ("strings/fr.strings.toml", "root fr"),
        ("strings/en.strings.toml", "root en"),
        ("strings/old/en.strings.toml", "root old en"),
        ("other.txt", "not below strings"),
    ] {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    let old = pack(&[
        ("strings/en.strings.json", "old en"),
        ("strings/de.strings.json", "old de"),
        ("stringsx/en.strings.json", "not below strings"),
    ]);
    mount(&app.registry, old).unwrap();
    mount(
        &app.registry,
        pack(&[("strings/en.strings.json", "new en")]),
    )
    .unwrap();

    let files: Vec<(String, String)> = project_files(&app.registry, "strings/")
        .into_iter()
        .map(|(path, data)| (path, String::from_utf8(data).unwrap()))
        .collect();
    let want = [
        ("strings/en.strings.json", "new en"),
        ("strings/de.strings.json", "old de"),
        ("strings/en.strings.toml", "root en"),
        ("strings/fr.strings.toml", "root fr"),
        ("strings/old/en.strings.toml", "root old en"),
    ];
    let want: Vec<(String, String)> = want
        .iter()
        .map(|(p, d)| (p.to_string(), d.to_string()))
        .collect();
    assert_eq!(files, want);
}

#[test]
fn a_project_files_source_stays_equal_while_its_bytes_do() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("project-file-source");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("intl")).unwrap();
    std::fs::write(root.join("intl/a.bin"), "root").unwrap();
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    let source = || project_file_source(&app.registry, "intl/a.bin").unwrap();
    let on_disk = source();
    assert!(source() == on_disk, "the same file");
    std::fs::write(root.join("intl/a.bin"), "root, longer").unwrap();
    assert!(source() != on_disk, "written again");
    mount(&app.registry, pack(&[("intl/a.bin", "packed")])).unwrap();
    let packed = source();
    assert!(packed != on_disk && source() == packed, "the newest mount");
    mount(&app.registry, pack(&[("intl/a.bin", "packed")])).unwrap();
    assert!(source() != packed, "another pack with the same bytes");
    assert!(project_file_source(&app.registry, "intl/none.bin").is_none());
}
