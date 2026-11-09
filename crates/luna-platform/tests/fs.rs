//! The file system a file dialog browses: listings, folders and path arithmetic, on a temp
//! folder.

use luna_platform::fs;

/// A fresh empty folder under the temp folder, unique to this test.
fn temp(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("luna-fs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.to_str().unwrap().to_string()
}

#[test]
fn a_folder_lists_its_files_and_folders_with_hidden_flags_and_times() {
    let dir = temp("list");
    std::fs::write(format!("{dir}/b.txt"), "b").unwrap();
    std::fs::write(format!("{dir}/.secret"), "s").unwrap();
    std::fs::create_dir(format!("{dir}/sub")).unwrap();
    let mut entries = fs::read_dir(&dir).unwrap();
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    let seen: Vec<_> = entries
        .iter()
        .map(|e| (&e.name[..], e.dir, e.hidden))
        .collect();
    assert_eq!(
        seen,
        [
            (".secret", false, true),
            ("b.txt", false, false),
            ("sub", true, false)
        ]
    );
    assert!(entries.iter().all(|e| e.modified > 0));
    assert!(fs::is_dir(&dir) && fs::is_file(&format!("{dir}/b.txt")));
    assert!(!fs::is_dir(&format!("{dir}/b.txt")) && !fs::is_file(&format!("{dir}/sub")));
    assert!(fs::read_dir(&format!("{dir}/missing")).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn create_dir_makes_a_folder_and_fails_when_it_exists() {
    let dir = temp("mkdir");
    let new = format!("{dir}/made");
    fs::create_dir(&new).unwrap();
    assert!(fs::is_dir(&new));
    assert!(fs::create_dir(&new).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[test]
fn absolute_joins_relative_paths_and_resolves_dots() {
    assert_eq!(fs::absolute("/a/b", "c"), "/a/b/c");
    assert_eq!(fs::absolute("/a/b", ".."), "/a");
    assert_eq!(fs::absolute("/a/b", "../c/./d/"), "/a/c/d");
    assert_eq!(fs::absolute("/a/b", "/x/../y"), "/y");
    assert_eq!(fs::absolute("/a", "../../.."), "/");
    assert_eq!(fs::absolute("/a/b", ""), "/a/b");
    let home = std::env::var("HOME").unwrap();
    assert_eq!(fs::absolute("/a", "~/docs"), fs::absolute(&home, "docs"));
}
